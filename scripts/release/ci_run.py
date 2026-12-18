#!/usr/bin/env python3
"""The CI run of a commit of main, which a release publishes the artifacts of.

Usage:
  ci_run.py wait <commit> [--repo OWNER/NAME] [--artifacts A,B,...] [--timeout S]
                          [--interval S] [--grace S]
  ci_run.py artifacts <run id> [--repo OWNER/NAME] [--artifacts A,B,...]

`wait` looks for the runs of .github/workflows/ci.yml on the branch main at <commit> (40 hex
digits), by a push or by hand (workflow_dispatch), through `gh api` (the token of gh: GH_TOKEN in a
workflow, which needs `actions: read`). The newest of them decides (a rerun keeps its run's id, so
its newest attempt counts):

- it is queued or in progress: it waits, polling every --interval seconds (default 30), up to
  --timeout seconds (default 3600), then exits 4;
- it failed (or was cancelled): exits 1, naming its failed jobs, also when an older run of the
  commit succeeded;
- it succeeded and holds every artifact of --artifacts, none expired: prints its id, exits 0;
- it succeeded without them (they expired, or the run made none), or there is no run at all after
  --grace seconds (default 120; a run shows up some seconds after its push): exits 3. The release
  workflow then builds the artifacts itself.

`artifacts` exits 0 when the run holds every artifact of --artifacts, none expired, else 3, naming
the missing ones: the job release of the release workflow checks the run the job ci found again,
as "Re-run failed jobs" reruns the former with the latter's output.

Both exit 5 when the GitHub API cannot be reached: a failed call of `gh api` (the network, a rate
limit) is retried up to 5 times, 10 s apart. Usage errors exit 2, a SIGINT (Ctrl-C) 130. Progress
goes to stderr, the run id alone to stdout. --repo defaults to {owner}/{repo}, which gh reads from
the git remote of the current directory. scripts/release/cut.sh waits on the release commit with
it before it tags it, and the job ci of .github/workflows/release.yml finds the run whose
artifacts the release publishes (docs/development.md, Releases).
"""

import argparse
import json
import os
import re
import subprocess
import sys
import time

WORKFLOW = "ci.yml"
BRANCH = "main"
EVENTS = ("push", "workflow_dispatch")

FOUND, FAILED, USAGE, NONE, TIMEOUT, UNREACHABLE, STOPPED = 0, 1, 2, 3, 4, 5, 130


def log(message):
    print(f"ci_run: {message}", file=sys.stderr, flush=True)


class GhError(Exception):
    pass


def gh_api(path, attempts=5, pause=None):
    """The JSON of `gh api <path>`, all pages of a list merged by gh (--paginate --slurp)."""
    if pause is None:
        # 10 s; the tests of scripts/tests/test_release.py set it to 0.
        pause = float(os.environ.get("CI_RUN_RETRY_PAUSE", "10"))
    for attempt in range(1, attempts + 1):
        result = subprocess.run(
            ["gh", "api", "--paginate", "--slurp", path],
            capture_output=True,
            text=True,
            check=False,
        )
        if result.returncode == 0:
            return json.loads(result.stdout)
        log(
            f"gh api {path} failed (attempt {attempt} of {attempts}): {result.stderr.strip()}"
        )
        if attempt < attempts:
            time.sleep(pause)
    raise GhError(f"gh api {path} failed {attempts} times")


def runs_of(repo, commit):
    """The runs of ci.yml on main at commit, by a push or by hand, the newest first."""
    pages = gh_api(
        f"repos/{repo}/actions/workflows/{WORKFLOW}/runs"
        f"?head_sha={commit}&branch={BRANCH}&per_page=100"
    )
    runs = [run for page in pages for run in page.get("workflow_runs", [])]
    runs = [
        run
        for run in runs
        if run.get("head_sha") == commit
        and run.get("head_branch") == BRANCH
        and run.get("event") in EVENTS
    ]
    return sorted(
        runs, key=lambda run: (run.get("created_at", ""), run["id"]), reverse=True
    )


def artifacts_of(repo, run_id):
    """The names of the artifacts of a run which have not expired."""
    pages = gh_api(f"repos/{repo}/actions/runs/{run_id}/artifacts?per_page=100")
    return {
        artifact["name"]
        for page in pages
        for artifact in page.get("artifacts", [])
        if not artifact.get("expired")
    }


def failed_jobs(repo, run_id):
    """The jobs of a run which failed or were cancelled, with their pages."""
    pages = gh_api(f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100")
    return [
        f"{job['name']} ({job['conclusion']}): {job.get('html_url', '')}"
        for page in pages
        for job in page.get("jobs", [])
        if job.get("conclusion")
        in ("failure", "cancelled", "timed_out", "startup_failure")
    ]


def missing_artifacts(repo, run_id, needed):
    return sorted(set(needed) - artifacts_of(repo, run_id))


def wait(repo, commit, needed, timeout, interval, grace):
    start = time.monotonic()
    last = None
    while True:
        runs = runs_of(repo, commit)
        elapsed = time.monotonic() - start
        if not runs:
            if elapsed >= grace:
                log(f"no run of {WORKFLOW} on {BRANCH} at {commit} after {grace:.0f} s")
                return NONE
            if last != "none":
                log(f"no run of {WORKFLOW} on {BRANCH} at {commit} yet")
                last = "none"
            time.sleep(interval)
            continue
        run = runs[0]
        where = f"run {run['id']} ({run['event']})"
        url = run.get("html_url", "")
        if run.get("status") != "completed":
            state = (run["id"], run.get("status"))
            if state != last:
                log(f"{where} is {run.get('status')}: {url}")
                last = state
            if elapsed >= timeout:
                log(f"run {run['id']} has not ended after {timeout:.0f} s")
                return TIMEOUT
            time.sleep(interval)
            continue
        if run.get("conclusion") != "success":
            log(f"{where} ended with {run.get('conclusion')}: {url}")
            for job in failed_jobs(repo, run["id"]):
                log(f"  {job}")
            return FAILED
        missing = missing_artifacts(repo, run["id"], needed)
        if missing:
            log(
                f"{where} succeeded without the artifacts {', '.join(missing)} "
                "(expired, or not made)"
            )
            return NONE
        log(f"{where} succeeded: {url}")
        print(run["id"])
        return FOUND


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    w = sub.add_parser("wait")
    w.add_argument("commit")
    w.add_argument("--timeout", type=float, default=3600)
    w.add_argument("--interval", type=float, default=30)
    w.add_argument("--grace", type=float, default=120)
    a = sub.add_parser("artifacts")
    a.add_argument("run_id")
    for command in (w, a):
        command.add_argument("--repo", default="{owner}/{repo}")
        command.add_argument("--artifacts", default="")
    args = parser.parse_args(argv)
    needed = [name for name in args.artifacts.split(",") if name]
    try:
        if args.command == "artifacts":
            if not re.fullmatch(r"[0-9]+", args.run_id):
                print(f"ci_run: {args.run_id}: not a run id", file=sys.stderr)
                return USAGE
            missing = missing_artifacts(args.repo, args.run_id, needed)
            if missing:
                log(
                    f"run {args.run_id} lacks the artifacts {', '.join(missing)} (expired?)"
                )
                return NONE
            log(f"run {args.run_id} holds the artifacts {', '.join(needed)}")
            return FOUND
        if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
            print(
                f"ci_run: {args.commit}: not a commit (40 hex digits)", file=sys.stderr
            )
            return USAGE
        return wait(
            args.repo, args.commit, needed, args.timeout, args.interval, args.grace
        )
    except GhError as error:
        log(f"{error}: could not reach the GitHub API; rerun")
        return UNREACHABLE
    except KeyboardInterrupt:
        log("stopped")
        return STOPPED


if __name__ == "__main__":
    sys.exit(main())

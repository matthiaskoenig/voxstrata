#!/usr/bin/env python3
"""The CI run of a commit of main, which a release publishes the artifacts of.

Usage:
  ci_run.py wait <commit> [--repo OWNER/NAME] [--artifacts A,B,...] [--timeout S]
                          [--interval S] [--grace S]

It looks for the runs of .github/workflows/ci.yml on the branch main at <commit> (40 hex digits),
by a push or by hand (workflow_dispatch), through `gh api` (the token of gh: GH_TOKEN in a
workflow, which needs `actions: read`), and:

- prints the id of the newest successful run which holds every artifact of --artifacts (not
  expired), and exits 0;
- waits while a run of the commit is queued or in progress, polling every --interval seconds
  (default 30), up to --timeout seconds (default 3600), then exits 4;
- exits 1 when the runs of the commit have all ended and none succeeded, naming the failed jobs
  of the newest;
- exits 3 when there is no such run: none at all after --grace seconds (default 120; a run shows
  up some seconds after its push), or successful ones without the artifacts (they expired, or the
  run made none). The release workflow then builds the artifacts itself.

Usage errors exit 2, a SIGINT (Ctrl-C) 130. Progress goes to stderr, the run id alone to stdout. A failed call of
`gh api` (the network, a rate limit) is retried up to 5 times, 10 s apart, then exits 1.
--repo defaults to {owner}/{repo}, which gh reads from the git remote of the current directory.
scripts/release/cut.sh waits on the release commit with it before it tags it, and the job ci of
.github/workflows/release.yml finds the run whose artifacts the release publishes
(docs/development.md, Releases).
"""

import argparse
import json
import re
import subprocess
import sys
import time

WORKFLOW = "ci.yml"
BRANCH = "main"
EVENTS = ("push", "workflow_dispatch")

FOUND, FAILED, USAGE, NONE, TIMEOUT, STOPPED = 0, 1, 2, 3, 4, 130


def log(message):
    print(f"ci_run: {message}", file=sys.stderr, flush=True)


class GhError(Exception):
    pass


def gh_api(path, attempts=5, pause=10.0):
    """The JSON of `gh api <path>`, all pages of a list merged by gh (--paginate --slurp)."""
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


def wait(repo, commit, needed, timeout, interval, grace):
    start = time.monotonic()
    last = None
    while True:
        runs = runs_of(repo, commit)
        successful = [run for run in runs if run.get("conclusion") == "success"]
        missing_in = []
        for run in successful:
            missing = sorted(set(needed) - artifacts_of(repo, run["id"]))
            if not missing:
                log(
                    f"run {run['id']} ({run['event']}) succeeded: {run.get('html_url', '')}"
                )
                print(run["id"])
                return FOUND
            missing_in.append((run, missing))
        running = [run for run in runs if run.get("status") != "completed"]
        elapsed = time.monotonic() - start
        if running:
            run = running[0]
            state = (run["id"], run.get("status"))
            if state != last:
                log(
                    f"run {run['id']} ({run['event']}) is {run.get('status')}: "
                    f"{run.get('html_url', '')}"
                )
                last = state
            if elapsed >= timeout:
                log(f"run {run['id']} has not ended after {timeout:.0f} s")
                return TIMEOUT
        elif missing_in:
            for run, missing in missing_in:
                log(
                    f"run {run['id']} succeeded without the artifacts {', '.join(missing)} "
                    "(expired, or not made)"
                )
            return NONE
        elif runs:
            run = runs[0]
            log(
                f"run {run['id']} ({run['event']}) ended with {run.get('conclusion')}: "
                f"{run.get('html_url', '')}"
            )
            for job in failed_jobs(repo, run["id"]):
                log(f"  {job}")
            return FAILED
        elif elapsed >= grace:
            log(f"no run of {WORKFLOW} on {BRANCH} at {commit} after {grace:.0f} s")
            return NONE
        elif last != "none":
            log(f"no run of {WORKFLOW} on {BRANCH} at {commit} yet")
            last = "none"
        time.sleep(interval)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    w = sub.add_parser("wait")
    w.add_argument("commit")
    w.add_argument("--repo", default="{owner}/{repo}")
    w.add_argument("--artifacts", default="")
    w.add_argument("--timeout", type=float, default=3600)
    w.add_argument("--interval", type=float, default=30)
    w.add_argument("--grace", type=float, default=120)
    args = parser.parse_args(argv)
    if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        print(f"ci_run: {args.commit}: not a commit (40 hex digits)", file=sys.stderr)
        return USAGE
    needed = [name for name in args.artifacts.split(",") if name]
    try:
        return wait(
            args.repo, args.commit, needed, args.timeout, args.interval, args.grace
        )
    except GhError as error:
        log(str(error))
        return FAILED
    except KeyboardInterrupt:
        log("stopped")
        return STOPPED


if __name__ == "__main__":
    sys.exit(main())

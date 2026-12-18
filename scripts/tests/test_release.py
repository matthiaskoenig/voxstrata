"""Tests of scripts/release: versions.py (the one version), cut.sh (a release: the commit, the
push, the wait for CI and the tag), ci_run.py (the CI run of a commit) and assets.py (the checks of
the assets a release publishes). gh is a stand-in here, which answers as GitHub's API would.

Run: uvx --with numpy --with matplotlib pytest -q scripts/tests/test_release.py
"""

import io
import json
import os
import shutil
import signal
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
RELEASE = ROOT / "scripts" / "release"
VERSIONS = RELEASE / "versions.py"
CUT = RELEASE / "cut.sh"
CI_RUN = RELEASE / "ci_run.py"
ASSETS = RELEASE / "assets.py"

# The files which carry the version.
VERSION_FILES = [
    "Cargo.toml",
    "crates/voxstrata-wasm/Cargo.toml",
    "wasm/host/Cargo.toml",
    "wasm/js/package.json",
    "crates/contracts/npm/package.json",
]
# The npm locks, whose versions `check` holds to the tag and npm writes.
LOCKS = ["wasm/js/package-lock.json", "crates/contracts/npm/package-lock.json"]

GIT_ENV = {
    "GIT_AUTHOR_NAME": "Test",
    "GIT_AUTHOR_EMAIL": "test@example.org",
    "GIT_COMMITTER_NAME": "Test",
    "GIT_COMMITTER_EMAIL": "test@example.org",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
}


def versions(*args, root=None):
    cmd = [sys.executable, str(VERSIONS)]
    if root is not None:
        cmd += ["--root", str(root)]
    return subprocess.run(cmd + list(args), check=False, capture_output=True, text=True)


def read_version(root, rel):
    path = Path(root) / rel
    if rel.endswith(".json"):
        return json.loads(path.read_text())["version"]
    data = tomllib.loads(path.read_text())
    if rel == "Cargo.toml":
        return data["workspace"]["package"]["version"]
    return data["package"]["version"]


def npm_lock(root, version):
    """The npm locks at version, as `npm install --package-lock-only` writes them from their
    package.json."""
    for rel in LOCKS:
        path = Path(root) / rel
        data = json.loads(path.read_text())
        data["version"] = version
        data["packages"][""]["version"] = version
        path.write_text(json.dumps(data, indent=2) + "\n")


def copy_version_files(root):
    """The repository's version files and npm locks into root, all at 0.1.1."""
    for rel in VERSION_FILES + LOCKS:
        (root / rel).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(ROOT / rel, root / rel)
    result = versions("set", "0.1.1", root=root)
    assert result.returncode == 0, result.stderr
    npm_lock(root, "0.1.1")


@pytest.fixture
def tree(tmp_path):
    """A copy of the repository's version files and npm locks, set to 0.1.1."""
    copy_version_files(tmp_path)
    return tmp_path


def test_a_tag_unlike_the_workspace_version_is_refused(tree):
    result = versions("check", "v0.1.2", root=tree)
    assert result.returncode == 1
    assert "Cargo.toml" in result.stderr
    assert versions("check", "v0.1.1", root=tree).returncode == 0
    # One file behind the others is named, alone.
    js = tree / "wasm/js/package.json"
    js.write_text(js.read_text().replace('"version": "0.1.1"', '"version": "0.1.0"', 1))
    result = versions("check", "v0.1.1", root=tree)
    assert result.returncode == 1
    assert "wasm/js/package.json" in result.stderr
    assert "wasm/host/Cargo.toml" not in result.stderr
    # A tag without its v, or not a version, is refused.
    assert versions("check", "0.1.1", root=tree).returncode == 1
    assert versions("check", "v0.1", root=tree).returncode == 1


def test_a_crate_with_its_own_version_is_refused(tree):
    crate = tree / "crates/extra/Cargo.toml"
    crate.parent.mkdir(parents=True)
    crate.write_text(
        '[package]\nname = "extra"\nversion = "0.1.1"\nedition.workspace = true\n'
    )
    result = versions("check", "v0.1.1", root=tree)
    assert result.returncode == 1
    assert "crates/extra/Cargo.toml" in result.stderr
    crate.write_text('[package]\nname = "extra"\nversion.workspace = true\n')
    assert versions("check", "v0.1.1", root=tree).returncode == 0


def test_a_stale_npm_lock_is_refused(tree):
    # The root version and that of packages[""] each count; the message names the npm command.
    lock = tree / "crates/contracts/npm/package-lock.json"
    data = json.loads(lock.read_text())
    data["packages"][""]["version"] = "0.1.0"
    lock.write_text(json.dumps(data, indent=2) + "\n")
    result = versions("check", "v0.1.1", root=tree)
    assert result.returncode == 1
    assert (
        'crates/contracts/npm/package-lock.json: packages[""].version 0.1.0, the tag v0.1.1 '
        "says 0.1.1; npm writes it: npm install --prefix crates/contracts/npm "
        "--package-lock-only --ignore-scripts"
    ) in result.stderr
    assert "wasm/js/package-lock.json" not in result.stderr
    npm_lock(tree, "0.1.1")
    data = json.loads((tree / "wasm/js/package-lock.json").read_text())
    data["version"] = "0.1.0"
    (tree / "wasm/js/package-lock.json").write_text(json.dumps(data))
    result = versions("check", "v0.1.1", root=tree)
    assert result.returncode == 1
    assert "wasm/js/package-lock.json: version 0.1.0" in result.stderr
    # A missing lock is refused.
    (tree / "wasm/js/package-lock.json").unlink()
    result = versions("check", "v0.1.1", root=tree)
    assert result.returncode == 1
    assert "wasm/js/package-lock.json: missing" in result.stderr


def test_a_missing_version_file_is_refused(tree):
    (tree / "crates/contracts/npm/package.json").unlink()
    for args in (["check", "v0.1.1"], ["set", "0.1.2"]):
        result = versions(*args, root=tree)
        assert result.returncode == 1
        assert "crates/contracts/npm/package.json: missing" in result.stderr
    assert read_version(tree, "Cargo.toml") == "0.1.1"


def test_the_repository_is_at_one_version():
    version = read_version(ROOT, "Cargo.toml")
    result = versions("check", f"v{version}")
    assert result.returncode == 0, result.stderr


def test_set_writes_every_file(tree):
    before = {rel: (tree / rel).read_text() for rel in VERSION_FILES + LOCKS}
    result = versions("set", "0.2.0-rc.1", root=tree)
    assert result.returncode == 0, result.stderr
    for rel in VERSION_FILES:
        assert read_version(tree, rel) == "0.2.0-rc.1", rel
        # Only the version line changed.
        old, new = before[rel].splitlines(), (tree / rel).read_text().splitlines()
        assert len(old) == len(new), rel
        assert sum(a != b for a, b in zip(old, new)) == 1, rel
    # The locks are npm's to write: until it has, check names them.
    for rel in LOCKS:
        assert (tree / rel).read_text() == before[rel], rel
    result = versions("check", "v0.2.0-rc.1", root=tree)
    assert result.returncode == 1
    assert all(rel in result.stderr for rel in LOCKS), result.stderr
    npm_lock(tree, "0.2.0-rc.1")
    assert versions("check", "v0.2.0-rc.1", root=tree).returncode == 0


def test_a_bad_version_is_refused(tree):
    before = {rel: (tree / rel).read_text() for rel in VERSION_FILES}
    for bad in ["0.2", "v0.2.0", "0.2.0-beta", "0.2.0-rc", "0.2.0-rc.1.2"]:
        result = versions("set", bad, root=tree)
        assert result.returncode == 1, bad
        assert bad in result.stderr
        assert versions("npm-tag", bad).returncode == 1, bad
    assert {rel: (tree / rel).read_text() for rel in VERSION_FILES} == before


def test_version_prints_the_workspace_version(tree):
    # The dry run of the release workflow checks v plus it.
    result = versions("version", root=tree)
    assert (result.returncode, result.stdout) == (0, "0.1.1\n"), result.stderr
    assert versions("set", "0.2.0-rc.1", root=tree).returncode == 0
    assert versions("version", root=tree).stdout == "0.2.0-rc.1\n"
    assert versions("version").stdout == f"{read_version(ROOT, 'Cargo.toml')}\n"


def test_an_rc_goes_to_next_and_a_release_to_latest():
    for version, tag in [
        ("0.2.0-rc.1", "next"),
        ("1.0.0-rc.12", "next"),
        ("0.2.0", "latest"),
    ]:
        result = versions("npm-tag", version)
        assert result.returncode == 0, result.stderr
        assert result.stdout == f"{tag}\n", version


def test_the_npm_job_publishes_tarballs_by_file_path():
    # npm reads an argument such as "packages/x.tgz" as the GitHub repository "packages/x.tgz"
    # (owner/repo shorthand) and runs git ls-remote over ssh, as the npm job of v0.2.0-rc.1 did;
    # only a path starting with "./" or "/" is a file to npm.
    workflow = (ROOT / ".github" / "workflows" / "release.yml").read_text()
    loops = [
        line for line in workflow.splitlines() if line.strip().startswith("for tgz in ")
    ]
    assert len(loops) == 1, loops
    paths = loops[0].strip().removeprefix("for tgz in ").removesuffix("; do").split()
    assert len(paths) == 2, paths
    for path in paths:
        assert path.strip('"').startswith(("./", "/")), path


def git(cwd, *args):
    env = {**os.environ, **GIT_ENV}
    return subprocess.run(
        ["git", *args], cwd=cwd, env=env, capture_output=True, text=True, check=True
    ).stdout.strip()


def repository(path):
    """A repository with the release scripts, the version files and the npm locks, on main at
    0.1.1."""
    path.mkdir()
    git(path, "init", "-q", "-b", "main")
    copy_version_files(path)
    shutil.copytree(
        RELEASE, path / "scripts/release", ignore=shutil.ignore_patterns("__pycache__")
    )
    git(path, "add", "-A")
    git(path, "commit", "-q", "-m", "init")
    return path


def cut(repo, version):
    env = {**os.environ, **GIT_ENV}
    return subprocess.run(
        ["bash", str(repo / "scripts/release/cut.sh"), version],
        cwd=repo,
        check=False,
        env=env,
        capture_output=True,
        text=True,
    )


def refused(repo, version, words):
    head, tags = git(repo, "rev-parse", "HEAD"), git(repo, "tag")
    result = cut(repo, version)
    assert result.returncode == 2, result.stdout + result.stderr
    assert words in result.stderr
    assert (git(repo, "rev-parse", "HEAD"), git(repo, "tag")) == (head, tags)
    assert read_version(repo, "Cargo.toml") == "0.1.1"


def test_cut_refuses_a_dirty_tree_or_another_branch(tmp_path):
    repo = repository(tmp_path / "repo")
    # A changed file, then an untracked one.
    (repo / "Cargo.toml").write_text((repo / "Cargo.toml").read_text() + "\n")
    refused(repo, "0.2.0", "clean")
    git(repo, "checkout", "-q", "--", "Cargo.toml")
    (repo / "notes.txt").write_text("x\n")
    refused(repo, "0.2.0", "clean")
    (repo / "notes.txt").unlink()
    # Another branch.
    git(repo, "checkout", "-q", "-b", "feature")
    refused(repo, "0.2.0", "main")
    git(repo, "checkout", "-q", "main")
    # A bad version.
    refused(repo, "0.2", "0.2")


def test_cut_refuses_a_main_unlike_origin_or_a_tag_taken(tmp_path):
    origin = tmp_path / "origin.git"
    repo = repository(tmp_path / "repo")
    git(tmp_path, "init", "-q", "--bare", "-b", "main", str(origin))
    git(repo, "remote", "add", "origin", str(origin))
    git(repo, "push", "-q", "origin", "main")
    # Another clone pushes a commit: the local main is behind origin/main.
    other = tmp_path / "other"
    git(tmp_path, "clone", "-q", str(origin), str(other))
    (other / "README").write_text("x\n")
    git(other, "add", "README")
    git(other, "commit", "-q", "-m", "more")
    git(other, "push", "-q", "origin", "main")
    refused(repo, "0.2.0", "origin/main")
    git(repo, "merge", "-q", "--ff-only", "origin/main")
    # A tag of that version on origin.
    git(other, "tag", "v0.2.0")
    git(other, "push", "-q", "origin", "v0.2.0")
    refused(repo, "0.2.0", "v0.2.0")
    # The version it is at already.
    refused(repo, "0.1.1", "0.1.1")


# Stand-ins for cargo and npm (cut.sh's step 2): each logs its arguments to $STUB_LOG, one line
# per call, and changes a lock the way the real tool would, so that the commit and the rollback
# have something to take: cargo appends to Cargo.lock, npm sets the versions of the
# package-lock.json of its --prefix to its package.json's. STUB_FAIL=<tool> makes that tool fail
# after its change, and STUB_SIGNAL="<tool> <signal>" makes it send the signal to cut.sh (its
# parent), as a Ctrl-C (INT) or a kill (TERM) would.
CHANGES = {
    "cargo": 'echo "cargo $*" >>Cargo.lock',
    "npm": """python3 - "$3" <<'EOF'
import json, sys
from pathlib import Path
dir = Path(sys.argv[1])
version = json.loads((dir / "package.json").read_text())["version"]
lock = dir / "package-lock.json"
data = json.loads(lock.read_text())
data["version"] = data["packages"][""]["version"] = version
lock.write_text(json.dumps(data, indent=2) + "\\n")
EOF""",
}
STUB = """#!/usr/bin/env bash
echo "{tool} $*" >>"$STUB_LOG"
{change}
read -r who signal <<<"${{STUB_SIGNAL:-}}"
if [[ "$who" == {tool} ]]; then kill -"$signal" "$PPID"; sleep 1; fi
if [[ "${{STUB_FAIL:-}}" == {tool} ]]; then echo "{tool}: failed" >&2; exit 1; fi
exit 0
"""


# A stand-in for gh (ci_run.py's `gh api --paginate --slurp <path>`): it logs its arguments to
# $STUB_LOG and answers as GitHub's API would for one run of ci.yml (id 7) on main at the commit
# asked for. STUB_CI is its state per call for the runs, comma separated, the last one repeated:
# running, success, failure, none (no run), noartifacts (a success whose artifacts expired),
# refailed (a newer run 8 which failed, after run 7, a success whose artifacts expired) or
# unreachable (every call fails, as without a network); $STUB_STATE counts the calls.
GH_STUB = r"""#!/usr/bin/env python3
import json, os, re, sys
from pathlib import Path

args = sys.argv[1:]
if os.environ.get("STUB_LOG"):
    with open(os.environ["STUB_LOG"], "a") as log:
        log.write("gh " + " ".join(args) + "\n")
if args[:1] != ["api"]:
    sys.exit(0)
path = args[-1]
states = os.environ.get("STUB_CI", "success").split(",")
counter = Path(os.environ["STUB_STATE"])
calls = int(counter.read_text()) if counter.exists() else 0
if states[-1] == "unreachable":
    print("gh: error connecting to api.github.com", file=sys.stderr)
    sys.exit(1)


def run(id, sha, status, conclusion, created):
    return {"id": id, "head_sha": sha, "head_branch": "main", "event": "push",
            "status": status, "conclusion": conclusion, "created_at": created,
            "html_url": f"https://example.org/runs/{id}"}


sha = re.search(r"head_sha=([0-9a-f]{40})", path)
artifacts = re.search(r"/runs/([0-9]+)/artifacts", path)
jobs = re.search(r"/runs/([0-9]+)/jobs", path)
if sha:
    counter.write_text(str(calls + 1))
    state = states[min(calls, len(states) - 1)]
    runs = []
    if state == "refailed":
        runs.append(run(7, sha[1], "completed", "success", "2026-01-01T00:00:00Z"))
        runs.append(run(8, sha[1], "completed", "failure", "2026-01-02T00:00:00Z"))
    elif state != "none":
        done = state != "running"
        conclusion = None if not done else ("failure" if state == "failure" else "success")
        status = "completed" if done else "in_progress"
        runs.append(run(7, sha[1], status, conclusion, "2026-01-01T00:00:00Z"))
    print(json.dumps([{"total_count": len(runs), "workflow_runs": runs}]))
elif artifacts:
    state = states[min(max(calls - 1, 0), len(states) - 1)]
    expired = state in ("noartifacts", "refailed")
    names = ["packages", "showcase", "voxstrata"]
    print(json.dumps([{"artifacts": [{"name": n, "expired": expired} for n in names]}]))
elif jobs:
    print(json.dumps([{"jobs": [
        {"name": "lint", "conclusion": "success", "html_url": "https://example.org/jobs/1"},
        {"name": "contract / packages", "conclusion": "failure",
         "html_url": f"https://example.org/runs/{jobs[1]}/jobs/2"},
    ]}]))
else:
    print(f"gh: no answer for {path}", file=sys.stderr)
    sys.exit(1)
"""


GITHUB_URL = "https://github.com/o/r.git"


def gh_stub(directory):
    path = directory / "gh"
    path.write_text(GH_STUB)
    path.chmod(0o755)
    return path


def released_repository(tmp_path):
    """A repository on main at 0.1.1 with an origin, and stand-ins for cargo, npm and gh. Its
    origin is configured as https://github.com/o/r.git, which git rewrites to a local bare
    repository (url.<path>.insteadOf): cut.sh reads o/r from the URL for gh."""
    origin = tmp_path / "origin.git"
    repo = repository(tmp_path / "repo")
    git(tmp_path, "init", "-q", "--bare", "-b", "main", str(origin))
    git(repo, "remote", "add", "origin", GITHUB_URL)
    git(repo, "config", f"url.{origin}.insteadOf", GITHUB_URL)
    git(repo, "push", "-q", "origin", "main")
    stubs = tmp_path / "bin"
    stubs.mkdir()
    for tool, change in CHANGES.items():
        path = stubs / tool
        path.write_text(STUB.format(tool=tool, change=change))
        path.chmod(0o755)
    gh_stub(stubs)
    return repo, origin, stubs


def cut_with_stubs(repo, stubs, *args, **env):
    env = {
        **os.environ,
        **GIT_ENV,
        "PATH": f"{stubs}{os.pathsep}{os.environ['PATH']}",
        "STUB_LOG": str(stubs / "calls.log"),
        "STUB_STATE": str(stubs / "state"),
        "CUT_CI_INTERVAL": "0.01",
        "CUT_CI_GRACE": "0",
        **env,
    }
    (stubs / "state").unlink(missing_ok=True)
    return subprocess.run(
        ["bash", str(repo / "scripts/release/cut.sh"), *args],
        cwd=repo,
        check=False,
        env=env,
        capture_output=True,
        text=True,
        timeout=120,
        # The test harness, not cut.sh, resets SIGINT and SIGTERM to their defaults in the
        # subprocess of cut.sh, as a terminal starts it: a shell ignores SIGINT in the commands
        # it starts in the background (nohup ... &, some CI runners), and bash cannot trap a
        # signal ignored when it starts.
        preexec_fn=default_signals,
    )


def default_signals():
    for signum in (signal.SIGINT, signal.SIGTERM):
        signal.signal(signum, signal.SIG_DFL)


def tool_calls(stubs, tool):
    return [
        line
        for line in (stubs / "calls.log").read_text().splitlines()
        if line.startswith(f"{tool} ")
    ]


def test_cut_pushes_main_waits_for_ci_and_pushes_the_tag(tmp_path):
    repo, origin, stubs = released_repository(tmp_path)
    start = git(repo, "rev-parse", "HEAD")
    result = cut_with_stubs(
        repo, stubs, "0.2.0-rc.1", STUB_CI="running,running,success"
    )
    assert result.returncode == 0, result.stdout + result.stderr
    # The versions, the three Cargo locks and the two npm locks, in that order.
    assert tool_calls(stubs, "cargo") + tool_calls(stubs, "npm") == [
        "cargo update --quiet --workspace",
        "cargo update --quiet --workspace --manifest-path crates/voxstrata-wasm/Cargo.toml",
        "cargo update --quiet --workspace --manifest-path wasm/host/Cargo.toml",
        *(
            f"npm install --prefix {d} --package-lock-only --ignore-scripts --no-audit"
            " --no-fund --loglevel=error"
            for d in ["wasm/js", "crates/contracts/npm"]
        ),
    ]
    # One commit on main with every change, and the annotated tag on it.
    head = git(repo, "rev-parse", "HEAD")
    assert git(repo, "rev-parse", "HEAD~1") == start
    assert git(repo, "log", "-1", "--format=%s") == "release: v0.2.0-rc.1"
    assert git(repo, "cat-file", "-t", "v0.2.0-rc.1") == "tag"
    assert git(repo, "rev-parse", "v0.2.0-rc.1^{commit}") == head
    assert git(repo, "status", "--porcelain", "--untracked-files=all") == ""
    changed = set(git(repo, "diff", "--name-only", "HEAD~1").splitlines())
    assert changed == set(VERSION_FILES) | set(LOCKS) | {"Cargo.lock"}
    for rel in VERSION_FILES:
        assert read_version(repo, rel) == "0.2.0-rc.1", rel
    # It waited for the CI run of the release commit (three looks at its runs) before the tag.
    runs = [call for call in tool_calls(stubs, "gh") if "/runs?" in call]
    assert len(runs) == 3, runs
    assert all(f"head_sha={head}" in call for call in runs), runs
    # Every call of gh names the repository of origin's URL.
    assert all(" repos/o/r/" in call for call in tool_calls(stubs, "gh"))
    # Both on origin: main at the release commit, the tag on it; and the dist-tag printed.
    assert git(origin, "rev-parse", "main") == head
    assert git(origin, "rev-parse", "v0.2.0-rc.1^{commit}") == head
    assert "npm dist-tag next" in result.stdout


def test_cut_leaves_main_untagged_when_ci_fails_and_tag_resumes(tmp_path):
    repo, origin, stubs = released_repository(tmp_path)
    result = cut_with_stubs(repo, stubs, "0.2.0", STUB_CI="failure")
    assert result.returncode == 1, result.stdout + result.stderr
    head = git(repo, "rev-parse", "HEAD")
    # main pushed with the release commit, no tag; the failed job and the way on named.
    assert git(repo, "log", "-1", "--format=%s") == "release: v0.2.0"
    assert git(origin, "rev-parse", "main") == head
    assert git(repo, "tag") == "" and git(origin, "tag") == ""
    assert "contract / packages (failure)" in result.stderr
    assert "cut.sh --tag 0.2.0" in result.stderr
    # cut.sh again refuses the version the files hold, and --tag refuses another one.
    for args, words in [
        (["0.2.0"], "hold 0.2.0 already"),
        (["--tag", "0.3.0"], "do not hold"),
    ]:
        result = cut_with_stubs(repo, stubs, *args)
        assert result.returncode == 2, result.stdout + result.stderr
        assert words in result.stderr
    # A fix forward on main, then --tag: the tag on main's head once CI passed on it.
    (repo / "README").write_text("fixed\n")
    git(repo, "add", "README")
    git(repo, "commit", "-q", "-m", "fix: the release")
    git(repo, "push", "-q", "origin", "main")
    fixed = git(repo, "rev-parse", "HEAD")
    result = cut_with_stubs(repo, stubs, "--tag", "0.2.0", STUB_CI="running,success")
    assert result.returncode == 0, result.stdout + result.stderr
    assert git(origin, "rev-parse", "v0.2.0^{commit}") == fixed
    assert "npm dist-tag latest" in result.stdout


@pytest.mark.parametrize(
    "state, words",
    [("none", "no run of ci.yml"), ("noartifacts", "no run of ci.yml")],
)
def test_cut_stops_without_a_ci_run(tmp_path, state, words):
    repo, origin, stubs = released_repository(tmp_path)
    result = cut_with_stubs(repo, stubs, "0.2.0", STUB_CI=state)
    assert result.returncode == 1, result.stdout + result.stderr
    assert words in result.stderr
    assert git(origin, "rev-parse", "main") == git(repo, "rev-parse", "HEAD")
    assert git(origin, "tag") == ""


def test_cut_says_when_the_api_cannot_be_reached(tmp_path):
    repo, origin, stubs = released_repository(tmp_path)
    result = cut_with_stubs(
        repo, stubs, "0.2.0", STUB_CI="unreachable", CI_RUN_RETRY_PAUSE="0"
    )
    assert result.returncode == 1, result.stdout + result.stderr
    assert "could not reach the GitHub API" in result.stderr
    assert "cut.sh --tag 0.2.0" in result.stderr
    assert git(origin, "tag") == ""


def test_cut_refuses_an_origin_which_is_no_github_repository(tmp_path):
    repo, origin, stubs = released_repository(tmp_path)
    git(repo, "remote", "set-url", "origin", str(origin))
    head = git(repo, "rev-parse", "HEAD")
    result = cut_with_stubs(repo, stubs, "0.2.0")
    assert result.returncode == 2, result.stdout + result.stderr
    assert "is no GitHub repository" in result.stderr
    assert git(repo, "rev-parse", "HEAD") == head
    assert not (stubs / "calls.log").exists()


def test_cut_rolls_back_when_the_push_fails(tmp_path):
    repo, origin, stubs = released_repository(tmp_path)
    start = git(repo, "rev-parse", "HEAD")
    hook = origin / "hooks" / "pre-receive"
    hook.write_text("#!/bin/sh\necho refused >&2\nexit 1\n")
    hook.chmod(0o755)
    result = cut_with_stubs(repo, stubs, "0.2.0")
    assert result.returncode == 1, result.stdout + result.stderr
    assert f"main goes back to {start}" in result.stderr
    assert git(repo, "rev-parse", "HEAD") == start
    assert git(repo, "status", "--porcelain", "--untracked-files=all") == ""
    assert git(origin, "rev-parse", "main") == start
    assert not tool_calls(stubs, "gh")


@pytest.mark.parametrize(
    "env, status, words",
    [
        ({"STUB_FAIL": "npm"}, 1, "failed (exit 1)"),
        ({"STUB_FAIL": "cargo"}, 1, "failed (exit 1)"),
        ({"STUB_SIGNAL": "cargo TERM"}, 143, "SIGTERM"),
        ({"STUB_SIGNAL": "npm TERM"}, 143, "SIGTERM"),
        ({"STUB_SIGNAL": "npm INT"}, 130, "SIGINT"),
    ],
)
def test_cut_rolls_back_on_a_failure_or_a_signal(tmp_path, env, status, words):
    repo, origin, stubs = released_repository(tmp_path)
    start = git(repo, "rev-parse", "HEAD")
    result = cut_with_stubs(repo, stubs, "0.2.0", **env)
    assert result.returncode == status, result.stdout + result.stderr
    assert words in result.stderr
    assert f"main goes back to {start}" in result.stderr
    # main where it was, the tree clean (the stand-ins' changes gone), no tag, nothing pushed.
    assert git(repo, "rev-parse", "HEAD") == start
    assert git(repo, "status", "--porcelain", "--untracked-files=all") == ""
    assert git(repo, "tag") == ""
    for rel in VERSION_FILES:
        assert read_version(repo, rel) == "0.1.1", rel
    assert git(origin, "rev-parse", "main") == start


# ci_run.py: the CI run of a commit, against the stand-in gh.
COMMIT = "0123456789abcdef0123456789abcdef01234567"


def ci_run(tmp_path, state, *args, command="wait"):
    stubs = tmp_path / "bin"
    stubs.mkdir(exist_ok=True)
    gh_stub(stubs)
    (stubs / "state").unlink(missing_ok=True)
    env = {
        **os.environ,
        "PATH": f"{stubs}{os.pathsep}{os.environ['PATH']}",
        "STUB_STATE": str(stubs / "state"),
        "STUB_CI": state,
        "CI_RUN_RETRY_PAUSE": "0",
    }
    line = [sys.executable, str(CI_RUN), command, *args]
    return subprocess.run(
        line, check=False, env=env, capture_output=True, text=True, timeout=60
    )


def runs_calls(tmp_path):
    return int((tmp_path / "bin" / "state").read_text())


FAST = ["--interval", "0.01", "--grace", "0", "--repo", "o/r"]


def test_ci_run_finds_a_successful_run_with_its_artifacts(tmp_path):
    result = ci_run(
        tmp_path, "success", COMMIT, "--artifacts", "packages,showcase", *FAST
    )
    assert result.returncode == 0, result.stderr
    assert result.stdout == "7\n"
    assert "run 7 (push) succeeded" in result.stderr


def test_ci_run_waits_for_a_run_going(tmp_path):
    state = "none,running,running,success"
    result = ci_run(
        tmp_path,
        state,
        COMMIT,
        "--artifacts",
        "packages",
        "--interval",
        "0.01",
        "--grace",
        "30",
        "--repo",
        "o/r",
    )
    assert result.returncode == 0, result.stderr
    assert result.stdout == "7\n"
    assert runs_calls(tmp_path) == 4
    assert "no run of ci.yml on main" in result.stderr
    assert "is in_progress" in result.stderr


def test_ci_run_fails_on_a_failed_run_naming_its_jobs(tmp_path):
    result = ci_run(tmp_path, "running,failure", COMMIT, *FAST)
    assert result.returncode == 1, result.stderr
    assert result.stdout == ""
    assert "ended with failure" in result.stderr
    assert (
        "contract / packages (failure): https://example.org/runs/7/jobs/2"
        in result.stderr
    )
    assert "lint" not in result.stderr


@pytest.mark.parametrize(
    "state, words",
    [
        ("none", "no run of ci.yml on main"),
        ("noartifacts", "without the artifacts packages"),
    ],
)
def test_ci_run_has_none_without_a_run_or_its_artifacts(tmp_path, state, words):
    result = ci_run(tmp_path, state, COMMIT, "--artifacts", "packages,showcase", *FAST)
    assert result.returncode == 3, result.stderr
    assert result.stdout == ""
    assert words in result.stderr


def test_ci_run_fails_when_the_newest_run_failed_after_a_success(tmp_path):
    # The newest run of the commit decides: its failure fails the release, even though an older
    # run succeeded (its artifacts expired here).
    result = ci_run(tmp_path, "refailed", COMMIT, "--artifacts", "packages", *FAST)
    assert result.returncode == 1, result.stderr
    assert "run 8 (push) ended with failure" in result.stderr
    assert "https://example.org/runs/8/jobs/2" in result.stderr


def test_ci_run_says_when_the_api_cannot_be_reached(tmp_path):
    result = ci_run(tmp_path, "unreachable", COMMIT, *FAST)
    assert result.returncode == 5, result.stderr
    assert "could not reach the GitHub API; rerun" in result.stderr
    result = ci_run(tmp_path, "unreachable", "7", "--repo", "o/r", command="artifacts")
    assert result.returncode == 5, result.stderr


@pytest.mark.parametrize("state, status", [("success", 0), ("noartifacts", 3)])
def test_ci_run_artifacts_of_a_run(tmp_path, state, status):
    result = ci_run(
        tmp_path,
        state,
        "7",
        "--repo",
        "o/r",
        "--artifacts",
        "packages,showcase",
        command="artifacts",
    )
    assert result.returncode == status, result.stderr
    if status:
        assert "lacks the artifacts packages, showcase" in result.stderr


def test_ci_run_times_out_on_a_run_going(tmp_path):
    result = ci_run(tmp_path, "running", COMMIT, "--timeout", "0", *FAST)
    assert result.returncode == 4, result.stderr
    assert "has not ended" in result.stderr


def test_ci_run_refuses_a_bad_commit(tmp_path):
    result = ci_run(tmp_path, "success", "58466c32", *FAST)
    assert result.returncode == 2
    assert "not a commit" in result.stderr


# assets.py: the packages and the showcase against the version and the commit.
def add(tar, name, data):
    info = tarfile.TarInfo(name)
    info.size = len(data)
    tar.addfile(info, io.BytesIO(data))


def write_assets(
    root, version="0.2.0", commit=COMMIT, golden=None, record=None, showcase=None
):
    """The three built assets as the release takes them, naming version and commit unless a
    field is given."""
    root.mkdir(exist_ok=True)
    for name in ["contract", "wasm"]:
        with tarfile.open(root / f"voxstrata-{name}-{version}.tgz", "w:gz") as tar:
            meta = {"name": f"@voxstrata/{name}", "version": version}
            add(tar, "package/package.json", json.dumps(meta).encode())
            if name == "contract":
                manifest = {
                    "voxstrata": version,
                    "commit": commit[:12],
                    **(golden or {}),
                }
                add(tar, "package/golden/manifest.json", json.dumps(manifest).encode())
            else:
                fields = {
                    "VOXSTRATA_VERSION": version,
                    "VOXSTRATA_COMMIT": commit[:12],
                    **(record or {}),
                }
                text = "# the build record\n" + "".join(
                    f"{k}={v}\n" for k, v in fields.items()
                )
                add(tar, "package/artifacts.env", text.encode())
    with tarfile.open(root / f"voxstrata-showcase-{version}.tar", "w") as tar:
        add(tar, "LICENSE", b"MIT\n")
        manifest = {"voxstrata": version, "commit": commit, **(showcase or {})}
        add(tar, "manifest.json", json.dumps(manifest).encode())


def assets(*args):
    return subprocess.run(
        [sys.executable, str(ASSETS), *map(str, args)],
        check=False,
        capture_output=True,
        text=True,
    )


def test_assets_of_the_version_and_commit_pass(tmp_path):
    write_assets(tmp_path / "a")
    result = assets("check", "0.2.0", COMMIT, tmp_path / "a")
    assert result.returncode == 0, result.stderr
    assert "name 0.2.0 and the commit 0123456789ab" in result.stdout


@pytest.mark.parametrize(
    "fields, words",
    [
        ({"golden": {"commit": "fedcba987654"}}, "the commit of the golden stores"),
        ({"golden": {"voxstrata": "0.1.1"}}, "the version of the golden stores"),
        ({"record": {"VOXSTRATA_COMMIT": "unknown"}}, "VOXSTRATA_COMMIT is 'unknown'"),
        ({"record": {"VOXSTRATA_VERSION": "0.1.1"}}, "VOXSTRATA_VERSION"),
        ({"showcase": {"commit": "f" * 40}}, "the commit of manifest.json"),
        ({"showcase": {"voxstrata": "0.1.1"}}, "the version of manifest.json"),
    ],
)
def test_assets_of_another_build_are_refused(tmp_path, fields, words):
    write_assets(tmp_path / "a", **fields)
    result = assets("check", "0.2.0", COMMIT, tmp_path / "a")
    assert result.returncode == 1, result.stdout
    assert words in result.stderr


def test_assets_of_another_version_or_missing_are_refused(tmp_path):
    write_assets(tmp_path / "a", version="0.2.0-rc.3")
    result = assets("check", "0.2.0", COMMIT, tmp_path / "a")
    assert result.returncode == 1
    for name in ["contract-0.2.0.tgz", "wasm-0.2.0.tgz", "showcase-0.2.0.tar"]:
        assert f"voxstrata-{name}: missing" in result.stderr
    # A tarball whose package.json has another version than its name.
    (tmp_path / "a" / "voxstrata-contract-0.2.0-rc.3.tgz").rename(
        tmp_path / "a" / "voxstrata-contract-0.2.0.tgz"
    )
    result = assets("check", "0.2.0", COMMIT, tmp_path / "a")
    assert "the version of package.json is '0.2.0-rc.3'" in result.stderr


def test_assets_usage(tmp_path):
    assert assets("check", "0.2", COMMIT, tmp_path).returncode == 2
    assert assets("check", "0.2.0", "58466c32", tmp_path).returncode == 2
    assert assets("check", "0.2.0", COMMIT).returncode == 2

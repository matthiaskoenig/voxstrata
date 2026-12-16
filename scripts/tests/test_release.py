"""Tests of scripts/release: versions.py (the one version) and cut.sh (a release, locally).

Run: uvx --with numpy --with matplotlib pytest -q scripts/tests/test_release.py
"""

import json
import os
import shutil
import signal
import subprocess
import sys
import tomllib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
RELEASE = ROOT / "scripts" / "release"
VERSIONS = RELEASE / "versions.py"
CUT = RELEASE / "cut.sh"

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


def released_repository(tmp_path):
    """A repository on main at 0.1.1 with an origin, and stand-ins for cargo and npm."""
    origin = tmp_path / "origin.git"
    repo = repository(tmp_path / "repo")
    git(tmp_path, "init", "-q", "--bare", "-b", "main", str(origin))
    git(repo, "remote", "add", "origin", str(origin))
    git(repo, "push", "-q", "origin", "main")
    stubs = tmp_path / "bin"
    stubs.mkdir()
    for tool, change in CHANGES.items():
        path = stubs / tool
        path.write_text(STUB.format(tool=tool, change=change))
        path.chmod(0o755)
    return repo, origin, stubs


def cut_with_stubs(repo, stubs, version, **env):
    env = {
        **os.environ,
        **GIT_ENV,
        "PATH": f"{stubs}{os.pathsep}{os.environ['PATH']}",
        "STUB_LOG": str(stubs / "calls.log"),
        **env,
    }
    return subprocess.run(
        ["bash", str(repo / "scripts/release/cut.sh"), version],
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


def test_cut_commits_and_tags_a_release_and_pushes_nothing(tmp_path):
    repo, origin, stubs = released_repository(tmp_path)
    start = git(repo, "rev-parse", "HEAD")
    result = cut_with_stubs(repo, stubs, "0.2.0-rc.1")
    assert result.returncode == 0, result.stdout + result.stderr
    # The versions, the three Cargo locks and the two npm locks, in that order.
    calls = (stubs / "calls.log").read_text().splitlines()
    assert calls == [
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
    assert git(repo, "rev-parse", "HEAD~1") == start
    assert git(repo, "log", "-1", "--format=%s") == "release: v0.2.0-rc.1"
    assert git(repo, "cat-file", "-t", "v0.2.0-rc.1") == "tag"
    assert git(repo, "rev-parse", "v0.2.0-rc.1^{commit}") == git(
        repo, "rev-parse", "HEAD"
    )
    assert git(repo, "status", "--porcelain", "--untracked-files=all") == ""
    changed = set(git(repo, "diff", "--name-only", "HEAD~1").splitlines())
    assert changed == set(VERSION_FILES) | set(LOCKS) | {"Cargo.lock"}
    for rel in VERSION_FILES:
        assert read_version(repo, rel) == "0.2.0-rc.1", rel
    # It prints the push and the dist-tag, and pushes nothing.
    assert "git push origin main v0.2.0-rc.1" in result.stdout
    assert "npm dist-tag next" in result.stdout
    assert git(origin, "rev-parse", "main") == start
    assert git(origin, "tag") == ""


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

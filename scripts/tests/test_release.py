"""Tests of scripts/release: versions.py (the one version) and cut.sh (a release, locally).

Run: uvx --with numpy --with matplotlib pytest -q scripts/tests/test_release.py
"""

import json
import os
import shutil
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


@pytest.fixture
def tree(tmp_path):
    """A copy of the repository's version files, set to 0.1.1."""
    for rel in VERSION_FILES:
        (tmp_path / rel).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(ROOT / rel, tmp_path / rel)
    result = versions("set", "0.1.1", root=tmp_path)
    assert result.returncode == 0, result.stderr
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
    before = {rel: (tree / rel).read_text() for rel in VERSION_FILES}
    result = versions("set", "0.2.0-rc.1", root=tree)
    assert result.returncode == 0, result.stderr
    for rel in VERSION_FILES:
        assert read_version(tree, rel) == "0.2.0-rc.1", rel
        # Only the version line changed.
        old, new = before[rel].splitlines(), (tree / rel).read_text().splitlines()
        assert len(old) == len(new), rel
        assert sum(a != b for a, b in zip(old, new)) == 1, rel
    assert versions("check", "v0.2.0-rc.1", root=tree).returncode == 0


def test_a_bad_version_is_refused(tree):
    before = {rel: (tree / rel).read_text() for rel in VERSION_FILES}
    for bad in ["0.2", "v0.2.0", "0.2.0-beta", "0.2.0-rc", "0.2.0-rc.1.2"]:
        result = versions("set", bad, root=tree)
        assert result.returncode == 1, bad
        assert bad in result.stderr
        assert versions("npm-tag", bad).returncode == 1, bad
    assert {rel: (tree / rel).read_text() for rel in VERSION_FILES} == before


def test_an_rc_goes_to_next_and_a_release_to_latest():
    for version, tag in [
        ("0.2.0-rc.1", "next"),
        ("1.0.0-rc.12", "next"),
        ("0.2.0", "latest"),
    ]:
        result = versions("npm-tag", version)
        assert result.returncode == 0, result.stderr
        assert result.stdout == f"{tag}\n", version


def git(cwd, *args):
    env = {**os.environ, **GIT_ENV}
    return subprocess.run(
        ["git", *args], cwd=cwd, env=env, capture_output=True, text=True, check=True
    ).stdout.strip()


def repository(path):
    """A repository with the release scripts and the version files, on main at 0.1.1."""
    path.mkdir()
    git(path, "init", "-q", "-b", "main")
    for rel in VERSION_FILES:
        (path / rel).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(ROOT / rel, path / rel)
    shutil.copytree(
        RELEASE, path / "scripts/release", ignore=shutil.ignore_patterns("__pycache__")
    )
    assert versions("set", "0.1.1", root=path).returncode == 0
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

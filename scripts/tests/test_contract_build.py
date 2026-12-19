"""Tests of scripts/contract/build.sh, the contract packages of a build (its order and refusals).

Run: uvx pytest -q scripts/tests/test_contract_build.py

build.sh runs in a copy of the files it reads: a git checkout with schemas/, stand-ins for the
scripts it calls (golden.sh, pack-contract.sh, notices.sh, pack-wasm.sh) and for cargo, node, npm
and uvx on PATH. Each stand-in logs its call; none builds or runs anything.
"""

import os
import shutil
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
BUILD = ROOT / "scripts" / "contract" / "build.sh"
PACKING_TESTS = [
    "scripts/tests/test_pack_contract.py",
    "scripts/tests/test_pack_wasm.py",
]
# The golden geometry stores through zarr-python, which build.sh tests after the golden test.
GEOMETRY_ZARR_TEST = "scripts/tests/test_geometry_zarr.py"

GIT_ENV = {
    "GIT_AUTHOR_NAME": "Test",
    "GIT_AUTHOR_EMAIL": "test@example.org",
    "GIT_COMMITTER_NAME": "Test",
    "GIT_COMMITTER_EMAIL": "test@example.org",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
}

# A stand-in: logs its name, its arguments and the variables build.sh hands on, one line per call,
# to $STUB_LOG, then does what the real one would leave behind.
STUB = """#!/usr/bin/env bash
echo "{name} $* | golden=${{VOXSTRATA_GOLDEN_DIR:-}} require_wasm=${{VOXSTRATA_REQUIRE_WASM_BUILD:-}}\
 tgz=${{VOXSTRATA_WASM_TGZ:-}}" >>"$STUB_LOG"
{body}
exit 0
"""
TOOLS = {
    # write-schemas: STUB_SCHEMAS=stale changes a committed schema, new writes one git lacks.
    "cargo": """if [[ "$1" == run ]]; then
  case "${STUB_SCHEMAS:-}" in
    stale) echo '{"changed": true}' >schemas/a.schema.json ;;
    new) echo '{}' >schemas/b.schema.json ;;
  esac
fi""",
    "node": "",
    "npm": "",
    "uvx": "",
}
# The scripts build.sh calls, by their paths below scripts/.
SCRIPTS = {
    "contract/golden.sh": 'mkdir -p "$2"',
    "contract/pack-contract.sh": 'mkdir -p "$2" && touch "$2/voxstrata-contract-0.0.0.tgz"',
    "licenses/notices.sh": 'mkdir -p "${1%/*}" && touch "$1"',
    "contract/pack-wasm.sh": 'mkdir -p "$1" && touch "$1/voxstrata-wasm-0.0.0.tgz"',
}


def stub(path: Path, name: str, body: str) -> None:
    path.write_text(STUB.format(name=name, body=body))
    path.chmod(0o755)


@pytest.fixture
def repo(tmp_path):
    """A checkout with build.sh, its scripts' stand-ins and a committed schema."""
    repo = tmp_path / "repo"
    contract = repo / "scripts" / "contract"
    contract.mkdir(parents=True)
    shutil.copy2(BUILD, contract / "build.sh")
    for rel, body in SCRIPTS.items():
        path = repo / "scripts" / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        stub(path, path.name, body)
    (repo / "schemas").mkdir()
    (repo / "schemas" / "a.schema.json").write_text("{}\n")
    env = {**os.environ, **GIT_ENV}
    for args in (["init", "-q"], ["add", "-A"], ["commit", "-q", "-m", "init"]):
        subprocess.run(
            ["git", *args], cwd=repo, env=env, check=True, capture_output=True
        )
    tools = tmp_path / "bin"
    tools.mkdir()
    for name, body in TOOLS.items():
        stub(tools / name, name, body)
    binary = tmp_path / "voxstrata"
    binary.write_text("#!/bin/sh\nexit 0\n")
    binary.chmod(0o755)
    return repo


def build(repo: Path, *args: str, **env: str) -> subprocess.CompletedProcess:
    tools = repo.parent / "bin"
    env = {
        **{k: v for k, v in os.environ.items() if not k.startswith("VOXSTRATA_")},
        "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}",
        "STUB_LOG": str(repo.parent / "calls.log"),
        **env,
    }
    return subprocess.run(
        ["bash", str(repo / "scripts" / "contract" / "build.sh"), *args],
        cwd=repo.parent,
        check=False,
        env=env,
        capture_output=True,
        text=True,
        timeout=60,
    )


def calls(repo: Path) -> list[str]:
    log = repo.parent / "calls.log"
    return log.read_text().splitlines() if log.exists() else []


def binary(repo: Path) -> str:
    return str(repo.parent / "voxstrata")


def test_usage_errors_exit_2(repo):
    for args in [(), ("a",), ("a", "b", "c")]:
        result = build(repo, *args)
        assert result.returncode == 2, args
        assert "usage" in result.stderr
    not_executable = repo.parent / "notes.txt"
    not_executable.write_text("x\n")
    result = build(repo, str(not_executable), "out")
    assert result.returncode == 2
    assert "not an executable" in result.stderr
    assert calls(repo) == []


@pytest.mark.parametrize(
    "schemas, words",
    [("stale", "schemas/ is stale"), ("new", "schemas git does not track")],
)
def test_schemas_unlike_the_contracts_fail_first(repo, schemas, words):
    result = build(repo, binary(repo), "out", STUB_SCHEMAS=schemas)
    assert result.returncode == 1, result.stdout + result.stderr
    assert words in result.stderr
    assert "contract: schemas current failed (status 1)" in result.stderr
    # Nothing after the check ran.
    assert [c.split()[0] for c in calls(repo)] == ["cargo"]


def test_the_steps_without_the_browser_build(repo):
    out = repo.parent / "out"
    (out / "packages").mkdir(parents=True)
    (out / "packages" / "voxstrata-contract-0.0.1.tgz").touch()
    result = build(repo, binary(repo), str(out))
    assert result.returncode == 0, result.stdout + result.stderr
    assert "@voxstrata/wasm skipped: no browser build" in result.stdout
    golden = out / "golden"
    log = calls(repo)
    assert [c.split(" | ")[0] for c in log] == [
        "cargo run --quiet --locked -p contracts --example write-schemas",
        f"golden.sh {binary(repo)} {golden}",
        "cargo test --quiet --locked -p contracts --test golden -- --ignored",
        "uvx --with zarr>=3.1,<4 pytest -q -p no:cacheprovider " + GEOMETRY_ZARR_TEST,
        f"pack-contract.sh {golden} {out / 'packages'}",
        " ".join(["uvx pytest -q -p no:cacheprovider", *PACKING_TESTS]),
    ]
    # The golden tests and the packing scripts' tests get the golden stores; the tests need no
    # browser build here.
    assert f"golden={golden} " in log[2]
    assert f"golden={golden} " in log[3]
    assert f"golden={golden} require_wasm=0 " in log[5]
    # The tarball of an earlier run is gone; this run's is there.
    assert sorted(p.name for p in (out / "packages").iterdir()) == [
        "voxstrata-contract-0.0.0.tgz"
    ]


def test_a_required_browser_build_which_is_missing_fails(repo):
    result = build(repo, binary(repo), "out", VOXSTRATA_REQUIRE_WASM_BUILD="1")
    assert result.returncode == 1, result.stdout + result.stderr
    assert "VOXSTRATA_REQUIRE_WASM_BUILD=1 requires @voxstrata/wasm" in result.stderr
    assert not any(c.startswith("uvx pytest ") for c in calls(repo))


def test_the_steps_with_the_browser_build(repo):
    (repo / "target" / "wasm").mkdir(parents=True)
    (repo / "target" / "wasm" / "artifacts.env").write_text("# a build's record\n")
    out = repo.parent / "out"
    result = build(repo, binary(repo), str(out), VOXSTRATA_REQUIRE_WASM_BUILD="1")
    assert result.returncode == 0, result.stdout + result.stderr
    log = calls(repo)
    names = [c.split()[0] for c in log]
    assert names == [
        "cargo",
        "golden.sh",
        "cargo",
        "uvx",
        "pack-contract.sh",
        "notices.sh",
        "pack-wasm.sh",
        "node",
        "uvx",
    ]
    # The notice of the browser build, which pack-wasm.sh packs.
    assert log[5].startswith("notices.sh target/wasm/LICENSE-THIRD-PARTY |")
    assert (repo / "target" / "wasm" / "LICENSE-THIRD-PARTY").is_file()
    wasm_tgz = out / "packages" / "voxstrata-wasm-0.0.0.tgz"
    assert log[7].startswith("node --test wasm/js/test/packed.test.mjs |")
    assert log[7].endswith(f"tgz={wasm_tgz}")
    # The packing scripts' tests must find the whole build: a skip would fail them.
    assert "require_wasm=1 " in log[8]
    assert sorted(p.name for p in (out / "packages").iterdir()) == [
        "voxstrata-contract-0.0.0.tgz",
        "voxstrata-wasm-0.0.0.tgz",
    ]

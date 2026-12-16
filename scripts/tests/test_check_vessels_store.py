"""Tests of scripts/examples/check_vessels_store.py, the docs workflow's check of the vessel tree
example's store.

Run: uvx pytest -q scripts/tests/test_check_vessels_store.py
"""

import json
import subprocess
import sys
import tomllib
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[1]
ROOT = SCRIPTS.parent
CHECK = SCRIPTS / "examples" / "check_vessels_store.py"

REFUSED = (
    "result/2, written by slidesim: rerun it with voxstrata"  # voxstrata-rename: keep
)


ENGINE = next(
    p["version"]
    for p in tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]
    if p["name"] == "sbmlsim-abi"
)
WORKSPACE = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"][
    "version"
]


def _store(
    tmp_path: Path,
    version: str,
    build_key: str,
    *,
    engine: str = ENGINE,
    commit: str = "308f3c983990",
) -> Path:
    """A store's two records as the docs workflow's check reads them: the root of the version
    `version` and the run record with its build under `build_key`, written by voxstrata 0.0.9 (a
    release older than the workspace's, which the check takes)."""
    times = json.loads(
        (ROOT / "testdata/studies/vessels/vessels_10_ged.study.json").read_text()
    )["time"]["outputs"]
    store = tmp_path / "result.zarr"
    (store / "run").mkdir(parents=True)
    root = {
        "version": version,
        "complete": True,
        "written": len(times),
        "times": times,
    }
    run = {
        "sbmlsim_core": engine,
        build_key: {"version": "0.0.9", "commit": commit},
    }
    for path, attributes in ((store, root), (store / "run", run)):
        (path / "zarr.json").write_text(
            json.dumps(
                {"zarr_format": 3, "node_type": "group", "attributes": attributes}
            )
        )
    return store


def _check(store: Path) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, "-I", str(CHECK), str(store)],
        capture_output=True,
        text=True,
        check=False,
    )


def test_a_store_written_by_voxstrata_passes_naming_both_versions(tmp_path):
    result = _check(_store(tmp_path, "result/4", "voxstrata"))

    assert result.returncode == 0, result.stderr
    assert (
        f"vessel example: voxstrata 0.0.9 (308f3c983990), workspace {WORKSPACE}, "
        f"sbmlsim-core {ENGINE}, "
    ) in result.stdout


def test_a_store_of_another_sbmlsim_core_is_refused(tmp_path):
    result = _check(_store(tmp_path, "result/4", "voxstrata", engine="0.0.1"))

    assert result.returncode == 1
    assert (
        f"stale vessel example: sbmlsim-core 0.0.1, expected {ENGINE}" in result.stderr
    )
    assert "scripts/examples/vessels_ged.sh" in result.stderr
    assert "VESSELS_SHA256" in result.stderr


def test_a_store_without_its_commit_is_refused(tmp_path):
    result = _check(_store(tmp_path, "result/4", "voxstrata", commit=""))

    assert result.returncode == 1
    assert "does not identify its simulator commit" in result.stderr


def test_a_result_2_root_is_refused_naming_the_rerun(tmp_path):
    result = _check(_store(tmp_path, "result/2", "voxstrata"))  # voxstrata-rename: keep

    assert result.returncode == 1
    assert REFUSED in result.stderr


def test_a_run_record_built_before_the_rename_is_refused_naming_the_rerun(tmp_path):
    result = _check(_store(tmp_path, "result/4", "slidesim"))  # voxstrata-rename: keep

    assert result.returncode == 1
    assert REFUSED in result.stderr

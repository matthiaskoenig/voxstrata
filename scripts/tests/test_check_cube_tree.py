"""Tests of scripts/examples/check_cube_tree.py, the check of a cube tree geometry store before it
is packed for the viewer.

Run: uvx --with numpy --with matplotlib --with 'zarr>=3.1,<4' pytest -q scripts/tests/test_check_cube_tree.py
"""

import json
import subprocess
import sys
from pathlib import Path

CHECK = Path(__file__).resolve().parents[1] / "examples" / "check_cube_tree.py"
SHA = "0123456789abcdef0123456789abcdef01234567"


def _array(path: Path, shape: list[int]) -> None:
    path.mkdir(parents=True)
    (path / "zarr.json").write_text(
        json.dumps({"zarr_format": 3, "node_type": "array", "shape": shape})
    )


def _store(
    tmp_path: Path,
    *,
    fmt: str = "geometry/1",
    trees: str = "ABPV",
    edges: dict[str, int] | None = None,
    commit: str = SHA,
    dirty: bool = False,
    terminals: int = 44,
    terminal_data: tuple[str, ...] = (
        "label",
        "pressure",
        "flow_scaled",
        "pressure_flow",
    ),
) -> Path:
    """A store of a set of n = 10 (21 edges a tree, 44 terminals) as the check reads it."""
    store = tmp_path / "geometry.zarr"
    store.mkdir()
    attributes = {
        "voxstrata": {
            "format": fmt,
            "provenance": {"voxstrata": "0.2.0", "commit": commit, "dirty": dirty},
        }
    }
    (store / "zarr.json").write_text(
        json.dumps({"zarr_format": 3, "node_type": "group", "attributes": attributes})
    )
    for tree in trees:
        count = (edges or {}).get(tree, 21)
        _array(store / f"graphs/trees.{tree}/edges/radius_um", [count])
    _array(store / "points/trees.terminals/position", [terminals, 3])
    for name in terminal_data:
        _array(store / f"points/trees.terminals/{name}", [terminals])
    return store


def _check(store: Path, terminals: int = 10, commit: str = SHA):
    return subprocess.run(
        [
            sys.executable,
            "-I",
            str(CHECK),
            str(store),
            "--terminals",
            str(terminals),
            "--commit",
            commit,
        ],
        check=False,
        capture_output=True,
        text=True,
    )


def test_a_complete_store_passes(tmp_path):
    result = _check(_store(tmp_path))
    assert result.returncode == 0, result.stderr


def test_another_format_is_refused(tmp_path):
    result = _check(_store(tmp_path, fmt="geometry/9"))
    assert result.returncode == 1
    assert "geometry/9" in result.stderr


def test_a_missing_tree_is_refused(tmp_path):
    result = _check(_store(tmp_path, trees="APV"))
    assert result.returncode == 1
    assert "trees.B" in result.stderr


def test_other_edge_counts_are_refused(tmp_path):
    result = _check(_store(tmp_path, edges={"P": 20}))
    assert result.returncode == 1
    assert "trees.P" in result.stderr
    assert "20" in result.stderr and "21" in result.stderr


def test_other_terminal_counts_are_refused(tmp_path):
    result = _check(_store(tmp_path, terminals=40))
    assert result.returncode == 1
    assert "terminals" in result.stderr
    assert "40" in result.stderr and "44" in result.stderr


def test_a_dirty_build_is_refused(tmp_path):
    result = _check(_store(tmp_path, dirty=True))
    assert result.returncode == 1
    assert "dirty" in result.stderr


def test_another_commit_is_refused(tmp_path):
    result = _check(_store(tmp_path, commit="f" * 40))
    assert result.returncode == 1
    assert "commit" in result.stderr and "f" * 40 in result.stderr


def test_terminals_without_their_design_flows_are_refused(tmp_path):
    # The stores of a reader which skipped the sets' flows_scaled_L_per_min columns.
    result = _check(
        _store(tmp_path, terminal_data=("label", "pressure", "pressure_flow"))
    )
    assert result.returncode == 1
    assert "flow_scaled" in result.stderr


def test_terminals_without_their_labels_are_refused(tmp_path):
    # The stores of a writer which kept the labels in the group's attributes.
    result = _check(_store(tmp_path, terminal_data=("pressure", "flow_scaled")))
    assert result.returncode == 1
    assert "label" in result.stderr

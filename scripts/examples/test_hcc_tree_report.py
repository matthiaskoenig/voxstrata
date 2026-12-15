"""Run with uv run --with zarr --with matplotlib --with pytest pytest -qx scripts/examples/test_hcc_tree_report.py."""

import csv
import json

import numpy as np
import pytest
import zarr
from hcc_tree_report import SIDECARS, fractions, report


def test_native_report(tmp_path):
    run = tmp_path / "run"
    store = run / "result.zarr"
    root = zarr.open_group(store, mode="w")
    root.attrs["voxstrata"] = {
        "contract": "result/5",
        "grid": {"dims": [5, 1, 1], "voxel_um": 1000, "min_um": [0, 0, 0]},
        "fields": ["lenvatinib"],
        "times": [0, 3600],
        "provenance": {"test": True},
    }
    (store / "inputs").mkdir()
    (store / "inputs/study.resolved.json").write_text(
        json.dumps({"fields": [{"id": "lenvatinib", "porosity": 0.2}]})
    )
    theta = np.array([[[1, 0.5, 0, 0, 0.25]]], dtype="f4")
    root.create_array("properties/tissue_fraction/0", data=theta)
    root.create_array("properties/velocity_x/0", data=-theta)
    (run / "summary.json").write_text('{"device":"cpu"}')
    drug = root.create_group("fields/lenvatinib")
    drug.attrs["ome"] = {
        "multiscales": [
            {"name": "lenvatinib", "datasets": [{"path": "0"}, {"path": "1"}]}
        ]
    }
    for level, nx in enumerate((5, 3)):
        drug.create_array(
            str(level),
            shape=(2, 1, 1, nx),
            chunks=(1, 2, 2, 2),
            shards=(1, 2, 2, 4),
            dtype="f4",
        )
    drug["0"][:] = np.tile([1e-6, 4e-6, np.nan, np.nan, 2e-6], (2, 1, 1, 1))
    (run / "exclusive").mkdir()
    (run / "exclusive/version").write_text("exclusive/1\n")
    child = 2**24 + 1
    event = {
        "time": 12.5,
        "appliedS": 3600,
        "source": 1,
        "target": 0,
        "from": 0,
        "to": 1,
        "cellId": child,
        "previousId": 1,
        "parentId": 2,
        "clone": 2,
    }
    (run / "exclusive.jsonl").write_text(json.dumps(event) + "\n")
    for index in range(2):
        frame = run / "exclusive" / str(index)
        frame.mkdir()
        data = {
            "state": [index, 1, 255, 255, 2],
            "cell_id": [child if index else 1, 2, 0, 0, 5],
            "parent": [index * 2, 0, 0, 0, 0],
            "clone": [index * 2, 2, 0, 0, 5],
            "birth_s": [index * 12.5, 0, 0, 0, 0],
        }
        for key, (name, dtype) in SIDECARS.items():
            np.array(data[key], dtype=dtype).tofile(frame / name)

    out = tmp_path / "report"
    report(run, out)
    enriched = zarr.open_group(out / "result.zarr", mode="r")
    assert enriched.attrs["voxstrata"]["provenance"] == {"test": True}
    np.testing.assert_equal(enriched["properties/velocity_x/0"][:], -theta)
    assert (out / "summary.json").read_bytes() == (run / "summary.json").read_bytes()
    assert "cells.state" not in root.attrs["voxstrata"]["fields"]
    assert enriched["diagnostics/cell_id"][1, 0, 0, 0] == child
    state = enriched["fields/cells.state"]
    assert state.attrs["display"]["categories"][1]["label"] == "Sensitive"
    np.testing.assert_equal(state["1"][:, 0, 0, :], [[0, np.nan, 2], [1, np.nan, 2]])
    np.testing.assert_allclose(
        enriched["fields/cells.f_voxel_sensitive/1"][:, 0, 0, :],
        [[0.2, 0, 0], [0.6, 0, 0]],
    )
    with (out / "timecourse.csv").open() as stream:
        first, last = csv.DictReader(stream)
    assert float(first["liver_mm3"]) == pytest.approx(0.8)
    assert float(last["viable_mm3"]) == pytest.approx(1.4)
    assert float(last["blood_lenvatinib_nM"]) == pytest.approx(2)
    assert int(last["events"]) == 1
    assert (out / "summary.png").stat().st_size > 0


def test_cleared_patch_remains_distinct_from_fixed_blood():
    theta = np.array([0.75, 0.5, 0.0])
    parts = fractions(theta, 0.2, np.array([3, 4, 255]))
    np.testing.assert_allclose(parts["dead"], [0.6, 0, 0])
    np.testing.assert_allclose(parts["vacant"], [0, 0.4, 0])
    np.testing.assert_allclose(parts["blood"], [0.15, 0.1, 0])
    np.testing.assert_allclose(parts["lumen"], [0.25, 0.5, 1])
    with pytest.raises(ValueError, match="lumen mask"):
        fractions(theta, 0.2, np.array([3, 4, 0]))

"""Small sharded ROI with sparse lineage checkpoints and distinct vessel times."""

import json

import numpy as np
import pytest
import zarr
from hcc_roi_report import halve, report, snapshots
from hcc_tree_report import SIDECARS


def fixture(tmp_path):
    run = tmp_path / "run"
    store = run / "result.zarr"
    root = zarr.open_group(store, mode="w")
    grid = {"min_um": [1000, 0, 0], "voxel_um": 50, "dims": [5, 1, 1]}
    coarse = {"min_um": [0, 0, 0], "voxel_um": 500, "dims": [3, 1, 1]}
    times = [0, 3600, 7200]
    root.attrs["voxstrata"] = {
        "contract": "result/5",
        "grid": grid,
        "times": times,
        "fields": ["lenvatinib"],
        "properties": ["tissue_fraction", "lumen_fraction"],
    }
    meta = {
        "version": "roi-result/1",
        "lineage_version": "exclusive-snapshots/1",
        "source_grid": coarse,
        "grid": grid,
        "source_study_sha256": "abc",
        "times": times,
        "field": "lenvatinib",
        "porosity": 0.2,
        "full_lineage_indices": [0, 2],
        "interpolation": "tissue_weighted_trilinear",
    }
    (run / "roi-summary.json").write_text(json.dumps(meta))
    theta = np.array([[[1, 0.5, 0, 0, 0.25]]], dtype="f4")
    for key in (
        "properties/tissue_fraction",
        "properties/lumen_fraction",
        "fields/lenvatinib",
    ):
        image = root.create_group(key)
        image.attrs["ome"] = {
            "multiscales": [
                {"name": key.split("/")[-1], "datasets": [{"path": "0"}, {"path": "1"}]}
            ]
        }
        for level, nx in enumerate((5, 3)):
            if key.startswith("fields"):
                a = image.create_array(
                    str(level),
                    shape=(3, 1, 1, nx),
                    chunks=(1, 2, 2, 2),
                    shards=(1, 2, 2, 4),
                    dtype="f4",
                )
                a[:] = np.tile([1e-6, 4e-6, np.nan, np.nan, 2e-6][:nx], (3, 1, 1, 1))
            else:
                data = (
                    theta if level == 0 else np.array([[[0.75, 0, 0.25]]], dtype="f4")
                )
                image.create_array(
                    str(level), data=data if "tissue" in key else 1 - data
                )
    source = zarr.open_group(tmp_path / "global", mode="w")
    source.attrs["voxstrata"] = {
        "times": [0, 1800, 3600, 5400, 7200],
        "grid": coarse,
        "provenance": {"simulation": {"study": {"sha256": "abc"}}},
    }
    vessels = source.create_group("vessels", attributes={"trees": ["P"]})
    for key in ("start", "end", "radius", "tree", "flow"):
        vessels.create_array(key, data=np.array([1]))
    vessels.create_array(
        "lenvatinib", data=np.arange(5, dtype="f4")[:, None], chunks=(1, 1)
    )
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
    for i in range(3):
        d = run / "exclusive" / str(i)
        d.mkdir(parents=True)
        data = {
            "state": [int(i > 0), 1, 255, 255, 2],
            "cell_id": [child if i else 1, 2, 0, 0, 5],
            "clone": [2 if i else 0, 2, 0, 0, 5],
            "parent": [2 if i else 0, 0, 0, 0, 0],
            "birth_s": [12.5 if i else 0, 0, 0, 0, 0],
        }
        for key, (filename, dtype) in SIDECARS.items():
            if i != 1 or key == "state":
                np.array(data[key], dtype=dtype).tofile(d / filename)
    return run


def test_replay_and_subsample(tmp_path):
    run = fixture(tmp_path)
    rows = report(run, tmp_path / "report", tmp_path / "global")
    root = zarr.open_group(tmp_path / "report/result.zarr", mode="r")
    np.testing.assert_equal(
        root["diagnostics/cell_id"][:, 0, 0, 0], [1, 2**24 + 1, 2**24 + 1]
    )
    np.testing.assert_equal(root["vessels/lenvatinib"][:, 0], [0, 2, 4])
    np.testing.assert_equal(root["fields/cells.state/1"][1, 0, 0, :], [1, np.nan, 2])
    np.testing.assert_allclose(
        root["fields/cells.f_voxel_sensitive/1"][1, 0, 0, :], [0.6, 0, 0]
    )
    np.testing.assert_allclose(
        root["properties/cells.f_voxel_blood/1"][:].ravel(), [0.15, 0, 0.05]
    )
    assert rows[-1]["viable_mm3"] == pytest.approx(1.4 * 0.05**3)
    assert rows[-1]["blood_lenvatinib_nM"] == pytest.approx(2)
    totals = root["totals"]
    time = totals["time"]
    assert time.attrs["units"] == "s"
    assert time.attrs["long_name"] == "time"
    assert time.dtype == np.dtype("float64")
    assert time.chunks == (len(rows),)
    np.testing.assert_equal(time[:], [0, 3600, 7200])
    keys = ("viable", "sensitive", "resistant", "dead", "vacant", "retained")
    assert totals.attrs["names"] == [f"region.ROI.{k}_volume" for k in keys]
    for key in keys:
        series = totals[f"region.ROI.{key}_volume"]
        assert series.attrs["units"] == "mm^3"
        assert series.attrs["long_name"].endswith(" volume")
        assert series.shape == series.chunks == time.shape
        np.testing.assert_equal(series[:], [r[key + "_mm3"] for r in rows])
    assert [r["events"] for r in rows] == [0, 1, 0]
    assert np.fromfile(run / "exclusive/0/cell_id.u32", dtype="<u4")[0] == 1
    (run / "exclusive/2/cell_id.u32").write_bytes(bytes(20))
    with pytest.raises(ValueError, match="frame 2, cell_id"):
        list(snapshots(run, (1, 1, 5), [0, 3600, 7200]))


def test_global_exact_frames_and_fluxes(tmp_path):
    from hcc_roi_global import report as global_report

    fixture(tmp_path)
    source = tmp_path / "global"
    g = zarr.open_group(source, mode="r+")
    meta = g.attrs["voxstrata"]
    meta.update(
        contract="result/5",
        fields=["lenvatinib"],
        properties=["pressure", "tissue_fraction"],
    )
    g.attrs["voxstrata"] = meta
    study = {
        "time": {"outputs": [0, 3600, 7200]},
        "perfusion": {
            "k_across": 12,
            "viscosity": 2,
            "terminal_conductance_total_um3_per_s_pa": {},
        },
        "fields": [
            {"id": "lenvatinib", "diffusion": 0, "porosity": 0.2, "advection": True}
        ],
    }
    (source / "inputs").mkdir()
    path = source / "inputs/study.resolved.json"
    path.write_text(json.dumps(study))
    pressure = np.array([[[3.0, 2.0, 1.0]]], dtype="f4")
    g.create_array("properties/pressure/0", data=pressure)
    g.create_array("properties/tissue_fraction/0", data=np.ones_like(pressure))
    # result/5 with a domain: the viewer refuses a store which lacks the group
    domain = np.array([[[0, 1, 1]]], dtype="u1")
    g.create_array("domain/0", data=domain)
    image = g.create_group("fields/lenvatinib")
    image.attrs["ome"] = {
        "multiscales": [
            {
                "name": "lenvatinib",
                "axes": [{"name": "t", "unit": "second"}],
                "datasets": [
                    {
                        "path": "0",
                        "coordinateTransformations": [
                            {"type": "scale", "scale": [1800, 500, 500, 500]}
                        ],
                    }
                ],
            }
        ]
    }
    data = np.arange(5, dtype="f4")[:, None, None, None] * np.ones_like(pressure)
    image.create_array(
        "0",
        data=data,
        chunks=(1, 1, 1, 3),
        attributes={"range": [[i, i] for i in range(5)]},
    )
    out = tmp_path / "view"
    global_report(source, path, out)
    result = zarr.open_group(out / "result.zarr", mode="r")
    np.testing.assert_equal(result["fields/lenvatinib/0"][:], data[::2])
    np.testing.assert_equal(result["properties/pressure/0"][:], pressure)
    np.testing.assert_equal(result["domain/0"][:], domain)
    np.testing.assert_allclose(
        result["fields/flux.lenvatinib.x/0"][2, 0, 0, :], [0.024, 0.048, 0.024]
    )
    assert result["fields/lenvatinib/0"].attrs["range"] == [[0, 0], [2, 2], [4, 4]]
    assert result.attrs["voxstrata"]["times"] == [0, 3600, 7200]
    assert g.attrs["voxstrata"]["times"] == [0, 1800, 3600, 5400, 7200]


def test_pyramid_preserves_volume_through_odd_levels():
    a = np.arange(6 * 4 * 2, dtype="f4").reshape((6, 4, 2))
    b = halve(a)
    np.testing.assert_equal(b, a.reshape(3, 2, 2, 2, 1, 2).sum((1, 3, 5)))
    c = halve(b)
    assert c.shape == (2, 1, 1)
    assert c.sum() == a.sum()


def test_fraction_planes_use_exact_times_absolute_centres_and_lumen_mask(tmp_path):
    from hcc_roi_fractions import read_planes

    root = zarr.open_group(tmp_path / "slices", mode="w")
    root.attrs["voxstrata"] = {
        "grid": {"dims": [3, 2, 2], "voxel_um": 50, "min_um": [39000, 41000, 3000]},
        "times": [0, 3600, 604800, 2419200],
    }
    theta = np.ones((2, 2, 3), dtype="f4")
    theta[1, 0, 1] = 0
    theta[1, 1, 2] = 0.5
    root.create_array("properties/tissue_fraction/0", data=theta)
    for phase, frame in (("sensitive", 0), ("resistant", 2), ("dead", 3)):
        a = np.zeros((4, 2, 2, 3), dtype="f4")
        a[frame, 1, 1, 2] = 0.4
        root.create_array("fields/cells.f_voxel_" + phase + "/0", data=a)
    planes, meta = read_planes(root, 0.2)
    assert meta["extent_mm"] == [39, 39.15, 41, 41.1]
    assert meta["z_center_mm"] == 3.075
    assert meta["frame_indices"] == [0, 2, 3]
    assert planes["dead"].mask[2, 0, 1]
    np.testing.assert_allclose(planes["resistant"][:, 1, 2], [0, 0.4, 0])
    root["fields/cells.f_voxel_dead/0"][2, 1, 1, 2] = 0.4
    with pytest.raises(ValueError, match="Invalid exclusive fractions"):
        read_planes(root, 0.2)


def test_exposure_distinguishes_sparse_roi_samples_from_whole_box():
    import matplotlib.pyplot as plt
    from hcc_roi_summary import exposure

    roi = [
        {"time_s": 0, "day": 0, "blood_lenvatinib_nM": 0},
        {"time_s": 21600, "day": 0.25, "blood_lenvatinib_nM": 6},
    ]
    delivery = [
        {"time_s": 1800 * i, "blood_mean_nM": 13 if i == 4 else 0} for i in range(13)
    ]
    fig, ax = plt.subplots()
    try:
        exposure(ax, roi, delivery)
        box, samples = ax.lines
        assert box.get_label() == "Whole box · every 30 min"
        assert box.get_linestyle() == "-"
        assert box.get_xdata()[4] == pytest.approx(2 / 24)
        assert box.get_ydata()[4] == 13
        assert samples.get_label() == "ROI · saved snapshots"
        assert samples.get_linestyle() == "None"
        assert samples.get_marker() == "o"
        np.testing.assert_equal(samples.get_xdata(), [0, 0.25])
        np.testing.assert_equal(samples.get_ydata(), [0, 6])
        with pytest.raises(ValueError, match="half-hourly"):
            exposure(ax, roi, delivery[::2])
    finally:
        plt.close(fig)

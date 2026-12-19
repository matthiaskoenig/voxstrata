"""zarr-python reads the golden geometry/1 stores through the listing of their root (Zarr v3 inline
consolidated metadata), as a reader that cannot list a directory does: with every zarr.json below
the root removed, it finds every group and array the root lists and reads their chunks.

The stores are those of scripts/contract/golden.sh in VOXSTRATA_GOLDEN_DIR (else the test skips);
scripts/contract/build.sh runs it on them.

Run: VOXSTRATA_GOLDEN_DIR=<out dir>/golden uvx --with 'zarr>=3.1,<4' pytest -q
scripts/tests/test_geometry_zarr.py
"""

import json
import os
import shutil
from pathlib import Path

import pytest

zarr = pytest.importorskip("zarr")

GOLDEN = os.environ.get("VOXSTRATA_GOLDEN_DIR")
needs_golden = pytest.mark.skipif(
    not GOLDEN, reason="no golden stores (VOXSTRATA_GOLDEN_DIR)"
)


def _geometry_stores(golden: Path) -> dict[str, Path]:
    """The golden geometry/1 stores by case: each a case directory that is the store itself."""
    stores = {}
    for case in sorted(golden.iterdir()):
        root = case / "zarr.json"
        if not root.is_file():
            continue
        attributes = json.loads(root.read_text()).get("attributes", {})
        if attributes.get("voxstrata", {}).get("format") == "geometry/1":
            stores[case.name] = case
    return stores


def _listed_only(store: Path, tmp_path: Path) -> Path:
    """A copy of `store` without a zarr.json below its root: its nodes are only in the listing."""
    copy = tmp_path / store.name
    shutil.copytree(store, copy)
    for meta in copy.rglob("zarr.json"):
        if meta.parent != copy:
            meta.unlink()
    return copy


@needs_golden
def test_zarr_python_reads_the_geometry_stores_through_the_listing(tmp_path):
    stores = _geometry_stores(Path(GOLDEN))
    assert set(stores) == {"geometry-cube-quad", "geometry-slide-field"}
    for case, store in stores.items():
        listed = json.loads((store / "zarr.json").read_text())["consolidated_metadata"]
        group = zarr.open_consolidated(
            _listed_only(store, tmp_path), mode="r", zarr_format=3
        )
        members = dict(group.members(max_depth=None))
        assert sorted(members) == sorted(listed["metadata"]), case
        for name in ("graphs", "points", "polygons", "rasters"):
            assert isinstance(members[name], zarr.Group), f"{case}: {name}"

    cube = zarr.open_consolidated(
        _listed_only(stores["geometry-cube-quad"], tmp_path / "again"),
        mode="r",
        zarr_format=3,
    )
    radii = cube["graphs/trees.A/edges/radius_um"][:]
    assert radii.shape == (21,) and (radii > 0).all()
    label = cube["points/trees.terminals/label"]
    assert label.dtype == "uint8" and label.shape == (44,)
    names = label.attrs["label_names"]
    assert names == ["A", "B", "P", "V"]
    assert sorted({names[code] for code in label[:]}) == names
    assert "labels" not in cube["points/trees.terminals"].attrs

    slide = zarr.open_consolidated(
        _listed_only(stores["geometry-slide-field"], tmp_path / "slide"),
        mode="r",
        zarr_format=3,
    )
    (polygons,) = [name for name, _ in slide["polygons"].groups()]
    for part in ("areas", "edges"):
        tag = slide[f"polygons/{polygons}/{part}/tag"]
        value = slide[f"polygons/{polygons}/{part}/value"]
        assert tag.shape == value.shape, part
        assert max(tag[:]) < len(tag.attrs["tag_names"]), part

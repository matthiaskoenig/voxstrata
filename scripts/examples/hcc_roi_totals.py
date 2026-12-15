# /// script
# requires-python = ">=3.12"
# dependencies = ["numpy>=2", "zarr>=3.1,<4"]
# ///
"""Add cellular volume totals to an enriched ROI report from its timecourse.csv."""

import argparse
import csv
from pathlib import Path

import numpy as np
import zarr
from hcc_tree_report import PHASES, sha256

VOLUMES = {
    "viable": "Viable tumour (sensitive and resistant)",
    "sensitive": "Drug-sensitive viable tumour",
    "resistant": "Drug-resistant viable tumour",
    "dead": "Retained dead tumour",
    "vacant": "Cleared interstitial space",
    "retained": "Viable and retained dead tumour",
}


def add_totals(directory):
    store = directory / "result.zarr"
    csv_path = directory / "timecourse.csv"
    root = zarr.open_group(store, mode="r+")
    meta = root.attrs["voxstrata"]
    if "totals" in root or not (store / "hcc-roi.json").is_file():
        raise ValueError("Expected an enriched ROI store without totals")
    with csv_path.open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    if [float(r["time_s"]) for r in rows] != meta["times"]:
        raise ValueError("ROI timecourse does not match the output times")
    parts = (*PHASES, "blood", "lumen")
    volumes = {
        key: np.array([float(r[key + "_mm3"]) for r in rows])
        for key in (*parts, "viable", "retained")
    }
    grid = meta["grid"]
    volume = np.prod(grid["dims"]) * (grid["voxel_um"] / 1000) ** 3
    if (
        any(not np.isfinite(a).all() or (a < 0).any() for a in volumes.values())
        or not np.allclose(sum(volumes[k] for k in parts), volume, rtol=1e-12, atol=0)
        or not np.array_equal(
            volumes["sensitive"] + volumes["resistant"], volumes["viable"]
        )
        or not np.array_equal(volumes["viable"] + volumes["dead"], volumes["retained"])
    ):
        raise ValueError("Inconsistent cellular volumes")
    totals = root.create_group(
        "totals",
        attributes={
            "names": [f"region.ROI.{key}_volume" for key in VOLUMES],
            "timecourse_sha256": sha256(csv_path),
            "report_sha256": sha256(store / "hcc-roi.json"),
            "script_sha256": sha256(Path(__file__)),
        },
    )
    for key, description in VOLUMES.items():
        totals.create_array(
            f"region.ROI.{key}_volume",
            data=volumes[key],
            chunks=(len(rows),),
            fill_value=np.nan,
            compressors=[zarr.codecs.ZstdCodec(level=3)],
            attributes={"units": "mm^3", "description": description},
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    add_totals(parser.parse_args().directory)

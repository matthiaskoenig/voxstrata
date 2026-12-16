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
    if not (store / "hcc-roi.json").is_file():
        raise ValueError("Expected an enriched ROI store")
    with csv_path.open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    times = np.array([float(r["time_s"]) for r in rows])
    if not np.array_equal(times, meta["times"]):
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
    provenance = {
        "names": [f"region.ROI.{key}_volume" for key in VOLUMES],
        "timecourse_sha256": sha256(csv_path),
        "report_sha256": sha256(store / "hcc-roi.json"),
    }
    # The voxel viewer reads a separate curve axis even when it coincides
    # with the snapshot times. Only complete a prior export of the same CSV.
    if "totals" in root:
        totals = root["totals"]
        if any(totals.attrs.get(k) != v for k, v in provenance.items()):
            raise ValueError("Existing totals do not match this ROI report")
    else:
        totals = root.create_group("totals", attributes=provenance)

    def series(name, values, long_name, units, description):
        if name in totals:
            old = totals[name]
            if (
                old.attrs.get("long_name") != long_name
                or old.attrs.get("units") != units
                or not np.array_equal(old[:], values)
            ):
                raise ValueError(f"Inconsistent existing totals/{name}")
            return
        totals.create_array(
            name,
            data=values,
            chunks=(len(rows),),
            fill_value=np.nan,
            compressors=[zarr.codecs.ZstdCodec(level=3)],
            attributes={
                "long_name": long_name,
                "units": units,
                "description": description,
            },
        )

    for key, description in VOLUMES.items():
        series(
            f"region.ROI.{key}_volume",
            volumes[key],
            f"{description} volume",
            "mm^3",
            f"Volume of {description[0].lower() + description[1:]} in the ROI",
        )
    series("time", times, "time", "s", "Output times of the cellular volume curves")
    totals.attrs["script_sha256"] = sha256(Path(__file__))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    add_totals(parser.parse_args().directory)

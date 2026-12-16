# /// script
# requires-python = ">=3.12"
# dependencies = ["matplotlib>=3.9", "numpy>=2", "zarr>=3.1,<4"]
# ///
"""Plot native-resolution tumour phase fractions in the upper central z plane.

uv run scripts/examples/hcc_roi_fractions.py reports/roi/result.zarr docs/results/hcc-pk-tree
"""

import argparse
import hashlib
import json
from pathlib import Path

import matplotlib.pyplot as plt
import numpy as np
import zarr
from hcc_tree_comparison import save
from hcc_tree_report import sha256

DAYS = (0, 7, 28)
PHASES = ("sensitive", "resistant", "dead")


def digest(plane):
    return hashlib.sha256(plane.astype("<f4", copy=False).tobytes()).hexdigest()


def read_planes(root, phi):
    meta = root.attrs["voxstrata"]
    grid = meta["grid"]
    nx, ny, nz = grid["dims"]
    x, y, z = grid["min_um"]
    h = grid["voxel_um"]
    index = nz // 2
    extent = [x / 1000, (x + nx * h) / 1000, y / 1000, (y + ny * h) / 1000]
    theta = root["properties/tissue_fraction/0"][index]
    if theta.shape != (ny, nx) or not np.all((0 <= theta) & (theta <= 1)):
        raise ValueError("Invalid tissue fraction plane")
    times = [day * 86400 for day in DAYS]
    frames = [meta["times"].index(t) for t in times]
    planes = {}
    hashes = {}
    for phase in PHASES:
        path = f"fields/cells.f_voxel_{phase}/0"
        field = root[path]
        if field.shape != (len(meta["times"]), nz, ny, nx):
            raise ValueError(f"Unexpected axes in {path}")
        values = [field[i, index] for i in frames]
        hashes[path] = [digest(v) for v in values]
        planes[phase] = np.ma.array(
            values, mask=np.broadcast_to(theta == 0, (len(frames), ny, nx))
        )
    for i in range(len(frames)):
        parts = np.stack([planes[p].data[i] for p in PHASES])
        if (
            not np.isfinite(parts).all()
            or np.any(parts < 0)
            or np.any(np.count_nonzero(parts, axis=0) > 1)
            or np.any(parts.sum(axis=0) > theta * (1 - phi) + 1e-6)
        ):
            raise ValueError(f"Invalid exclusive fractions at output {frames[i]}")
    return planes, {
        "grid": grid,
        "frame_indices": frames,
        "times_s": times,
        "z_index": index,
        "z_center_mm": (z + (index + 0.5) * h) / 1000,
        "extent_mm": extent,
        "porosity": phi,
        "method": "Level 0 physical volume fractions on the cellular grid. Upper central z voxel, zero-based indices, absolute x and y. Masked where tissue fraction is zero.",
        "hash_format": "SHA-256 of the unmasked plane as little-endian float32 in y,x order, x fastest.",
        "tissue_fraction_sha256": digest(theta),
        "plane_sha256": hashes,
    }


def fractions(store, output):
    summary = json.loads((store / "roi-summary.json").read_text())
    root = zarr.open_group(store, mode="r")
    planes, info = read_planes(root, summary["porosity"])
    info["report_sha256"] = sha256(store / "hcc-roi.json")
    info["script_sha256"] = sha256(Path(__file__))
    fig, axes = plt.subplots(3, 3, figsize=(11.5, 9.7), sharex=True, sharey=True)
    fig.subplots_adjust(
        left=0.085, right=0.886, top=0.855, bottom=0.08, wspace=0.07, hspace=0.065
    )
    fig.text(
        0.085,
        0.942,
        "Tumour volume fractions in the cellular region",
        fontsize=18,
        weight="bold",
    )
    fig.text(
        0.085,
        0.903,
        f"{info['grid']['voxel_um']:g} µm voxels   /   z = {info['z_center_mm']:g} mm   /   Grey marks pure vessel lumen",
        fontsize=11,
        color="#40556a",
    )
    cmap = plt.get_cmap("viridis").with_extremes(bad="#cbd3df")
    for row, (phase, label) in enumerate(
        zip(PHASES, ("Sensitive", "Resistant", "Retained dead"), strict=True)
    ):
        for col, day in enumerate(DAYS):
            ax = axes[row, col]
            image = ax.imshow(
                planes[phase][col],
                extent=info["extent_mm"],
                origin="lower",
                interpolation="nearest",
                cmap=cmap,
                vmin=0,
                vmax=1,
            )
            if row == 0:
                ax.set_title(
                    f"Day {day}" if day else "Baseline",
                    fontsize=12,
                    weight="bold",
                    pad=8,
                )
            if col == 0:
                ax.set_ylabel(f"{label}   ·   y (mm)", fontsize=11)
            if row == 2:
                ax.set_xlabel("x (mm)", fontsize=11)
            ax.tick_params(length=0, pad=5)
    bar = fig.colorbar(image, cax=fig.add_axes((0.91, 0.24, 0.017, 0.455)))
    bar.set_label("Fraction of voxel volume", fontsize=11)
    output.mkdir(parents=True, exist_ok=True)
    save(fig, output, "fractions")
    (output / "fractions.json").write_text(json.dumps(info, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    with zarr.config.set({"async.concurrency": 4}):
        fractions(args.store, args.output)

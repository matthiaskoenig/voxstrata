# /// script
# requires-python = ">=3.12"
# dependencies = ["matplotlib>=3.9", "numpy>=2", "zarr>=3.1,<4"]
# ///
"""Plot whole-box tissue blood concentrations from native transport outputs.

uv run scripts/examples/hcc_roi_delivery.py native/global/result.zarr docs/results/hcc-pk-tree
"""

import argparse
import csv
from pathlib import Path

import matplotlib.pyplot as plt
import numpy as np
import zarr
from hcc_tree_comparison import save


def delivery(store, output):
    root = zarr.open_group(store, mode="r")
    meta = root.attrs["voxstrata"]
    times = np.asarray(meta["times"])
    if not np.array_equal(times, np.arange(0, 28 * 86400 + 1, 1800)):
        raise ValueError("Expected the complete half-hourly global time series")
    totals = root["totals"]
    if not np.array_equal(times, totals["time"][:]):
        raise ValueError("The totals and images have different output times")
    drug = root["fields/lenvatinib/0"]
    blood = meta["provenance"]["composition"]["blood_um3"]
    mean = totals["lenvatinib.amount.blood"][:] * 1e6 / blood
    low, high = np.asarray(drug.attrs["range"]).T * 1e6
    residual = totals["lenvatinib.residual"][:]
    if not np.all((low <= mean) & (mean <= high)):
        raise ValueError("Blood volume mean outside saved voxel range")

    output.mkdir(parents=True, exist_ok=True)
    with (output / "delivery.csv").open("w", newline="") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(
            [
                "time_s",
                "blood_mean_nM",
                "blood_min_nM",
                "blood_max_nM",
                "balance_residual",
            ]
        )
        writer.writerows(zip(times, mean, low, high, residual, strict=True))
    fig = plt.figure(figsize=(12, 7))
    fig.text(
        0.06,
        0.927,
        "Lenvatinib delivery through the liver vessel trees",
        fontsize=18,
        weight="bold",
    )
    grid = meta["grid"]
    z = grid["dims"][2] // 2
    z_mm = (grid["min_um"][2] + (z + 0.5) * grid["voxel_um"]) / 1000
    fig.text(
        0.06,
        0.874,
        f"Tissue blood at z = {z_mm:g} mm   /   {grid['voxel_um']:g} µm transport grid   /   Grey marks pure vessel lumen",
        color="#40556a",
    )
    lumen = root["properties/tissue_fraction/0"][z] == 0
    maps = fig.add_gridspec(
        1, 4, left=0.06, right=0.90, bottom=0.475, top=0.812, wspace=0.09
    )
    cmap = plt.get_cmap("viridis").with_extremes(bad="#cbd3df")
    ceiling = float(np.ceil(high.max()))
    for col, (day, hour) in enumerate(((1, 0.5), (1, 2), (1, 6), (28, 2))):
        index = meta["times"].index((day - 1) * 86400 + hour * 3600)
        ax = fig.add_subplot(maps[0, col])
        values = np.ma.masked_where(lumen, drug[index, z].astype(float) * 1e6)
        image = ax.imshow(
            values,
            origin="lower",
            cmap=cmap,
            vmin=0,
            vmax=ceiling,
            interpolation="nearest",
        )
        ax.set_title(
            f"Day {day} · {hour:g} h after dose", fontsize=11, weight="bold", loc="left"
        )
        ax.set_axis_off()
    bar = fig.colorbar(image, cax=fig.add_axes((0.918, 0.475, 0.014, 0.337)))
    bar.ax.set_title("nM", fontsize=11)

    graphs = fig.add_gridspec(
        1, 2, left=0.06, right=0.955, bottom=0.13, top=0.365, wspace=0.16
    )
    for col, day in enumerate((1, 28)):
        ax = fig.add_subplot(graphs[0, col])
        hours = (times - (day - 1) * 86400) / 3600
        pick = (hours >= 0) & (hours <= 24)
        ax.fill_between(
            hours[pick], low[pick], high[pick], color="#c5e1e6", label="Voxel range"
        )
        ax.plot(
            hours[pick],
            mean[pick],
            ".-",
            color="#11576c",
            lw=1.6,
            ms=4,
            label="Blood volume mean",
        )
        ax.set(
            xlim=(0, 24),
            xticks=range(0, 25, 4),
            ylim=(0, ceiling),
            xlabel="Time after dose (h)",
            ylabel="Lenvatinib (nM)",
        )
        ax.set_title(
            f"Day {day} · Whole box", fontsize=12, weight="bold", loc="left", pad=9
        )
        ax.set_axisbelow(True)
        ax.grid(axis="y", color="#e1e7ed")
        ax.tick_params(length=0, pad=5)
        ax.legend(loc="upper right", frameon=False, fontsize=9)
    fig.text(
        0.06,
        0.025,
        "Points show 30-minute outputs. Shading spans the lowest and highest tissue blood concentrations across the full grid, excluding resolved vessel lumens.",
        fontsize=9,
        color="#40556a",
    )
    save(fig, output, "delivery")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    delivery(args.store, args.output)

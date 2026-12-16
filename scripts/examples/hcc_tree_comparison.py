# /// script
# requires-python = ">=3.12"
# dependencies = ["matplotlib>=3.9", "numpy>=2", "zarr>=3.1,<4"]
# ///
"""Plot native vessel-tree HCC reports for 0 and 4 nM and optional loading.

uv run scripts/examples/hcc_tree_comparison.py REPORTS OUTPUT --loading
"""

import argparse
import csv
from pathlib import Path

import matplotlib.pyplot as plt
import numpy as np
import zarr

plt.rcParams.update(
    {
        "font.size": 10,
        "axes.spines.top": False,
        "axes.spines.right": False,
        "axes.edgecolor": "#99a8b8",
        "axes.labelcolor": "#40556a",
        "xtick.color": "#40556a",
        "ytick.color": "#40556a",
        "text.color": "#162f48",
        "svg.hashsalt": "hcc-tree-comparison",
    }
)


def save(fig, out, stem):
    fig.savefig(out / f"{stem}.png", dpi=180)
    svg = out / f"{stem}.svg"
    fig.savefig(svg, metadata={"Date": None})
    # Matplotlib splits long SVG paths across lines after a space.
    svg.write_text(
        "\n".join(line.rstrip() for line in svg.read_text().splitlines()) + "\n"
    )
    plt.close(fig)


def comparison(reports, out):
    rows = []
    for dose in (0, 4):
        with (reports / f"{dose}nM/timecourse.csv").open() as stream:
            for record in csv.DictReader(stream):
                retained = float(record["viable_mm3"]) + float(record["dead_mm3"])
                rows.append({"inlet_nM": dose, **record, "retained_mm3": retained})

    with (out / "comparison.csv").open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)

    fig, axes = plt.subplots(2, 3, figsize=(12, 6.7))
    fig.subplots_adjust(
        left=0.075, right=0.985, bottom=0.14, top=0.80, wspace=0.34, hspace=0.45
    )
    panels = [
        ("viable_mm3", "Viable tumour", (0, 1500)),
        ("sensitive_mm3", "Sensitive tumour", (0, 1000)),
        ("resistant_mm3", "Resistant tumour", (460, 500)),
        ("dead_mm3", "Retained dead tissue", (0, 700)),
        ("vacant_mm3", "Cleared patches", (0, 500)),
        ("blood_lenvatinib_nM", "Blood lenvatinib", (0, 4.35)),
    ]
    for ax, (key, title, limits) in zip(axes.flat, panels, strict=True):
        for dose, color, ls in [(0, "#376697", "--"), (4, "#bd501f", "-")]:
            case = [r for r in rows if r["inlet_nM"] == dose]
            days = [float(r["day"]) for r in case]
            values = [float(r[key]) for r in case]
            ax.step(
                days,
                values,
                where="post",
                label=f"{dose} nM inlet",
                color=color,
                ls=ls,
                lw=2,
                clip_on=False,
                zorder=3,
            )
            ax.plot(
                days[-1], values[-1], "o", ms=4, color=color, clip_on=False, zorder=4
            )
        ax.set(
            xlim=(0, 28),
            ylim=limits,
            xticks=[0, 7, 14, 21, 28],
            ylabel="Volume (mm³)"
            if key.endswith("mm3")
            else "Volume-weighted mean (nM)",
        )
        ax.set_title(title, loc="left", fontsize=12, weight="bold", pad=9)
        ax.grid(axis="y", color="#e1e7ed", lw=0.85)
        ax.tick_params(length=0, pad=5)
    fig.text(0.075, 0.926, "HCC response to lenvatinib", fontsize=19, weight="bold")
    fig.text(
        0.075,
        0.878,
        "Vessel tree 10   /   1 mm voxels   /   Fixed perfusion",
        color="#40556a",
        fontsize=11,
    )
    fig.legend(
        *axes.flat[0].get_legend_handles_labels(),
        loc="upper right",
        bbox_to_anchor=(0.99, 0.968),
        ncols=2,
        fontsize=11,
        frameon=False,
        handlelength=2.8,
    )
    fig.text(0.53, 0.058, "Time (days)", ha="center", fontsize=11)
    fig.text(
        0.075,
        0.01,
        "Steps hold each saved value until the next snapshot. Blood means exclude resolved vessel lumens.",
        fontsize=9,
        color="#40556a",
    )
    save(fig, out, "comparison")


def loading(reports, out):
    run = reports / "loading"
    with (run / "timecourse.csv").open() as stream:
        rows = list(csv.DictReader(stream))
    seconds = np.array([float(r["time_s"]) for r in rows])
    blood = np.array([float(r["blood_lenvatinib_nM"]) for r in rows])
    root = zarr.open_group(run / "result.zarr", mode="r")
    meta = root.attrs["voxstrata"]
    if not np.array_equal(seconds, meta["times"]):
        raise ValueError("CSV and loading snapshot times disagree")
    grid = meta["grid"]
    z = grid["dims"][2] // 2
    z_mm = (grid["min_um"][2] + (z + 0.5) * grid["voxel_um"]) / 1000
    lumen = root["properties/tissue_fraction/0"][z] == 0
    drug = root["fields/lenvatinib/0"]
    fig = plt.figure(figsize=(12, 7))
    fig.text(
        0.06, 0.927, "Lenvatinib loading at a 4 nM inlet", fontsize=19, weight="bold"
    )
    fig.text(
        0.06,
        0.875,
        f"Tissue blood at z = {z_mm:g} mm   /   1 mm voxels   /   Grey marks pure vessel lumen",
        color="#40556a",
        fontsize=11,
    )
    images = fig.add_gridspec(
        1, 4, left=0.06, right=0.90, bottom=0.475, top=0.812, wspace=0.09
    )
    cmap = plt.get_cmap("viridis").with_extremes(bad="#cbd3df")
    for col, time in enumerate((0.5, 1, 5, 30)):
        ax = fig.add_subplot(images[0, col])
        index = meta["times"].index(time)
        values = np.ma.masked_where(lumen, drug[index, z].astype(float) * 1e6)
        image = ax.imshow(
            values, origin="lower", cmap=cmap, vmin=0, vmax=4, interpolation="nearest"
        )
        ax.set_title(f"{time:g} s", fontsize=12, weight="bold", loc="left")
        ax.set_axis_off()
    colorbar = fig.colorbar(
        image, cax=fig.add_axes((0.918, 0.475, 0.014, 0.337)), ticks=range(5)
    )
    colorbar.ax.set_title("nM", fontsize=11)
    plots = fig.add_gridspec(
        1, 2, left=0.06, right=0.955, bottom=0.13, top=0.365, wspace=0.16
    )
    for col, (title, ticks) in enumerate(
        (
            ("First 30 seconds", [0, 5, 10, 15, 20, 25, 30]),
            ("Full loading interval", [0, 60, 120, 180, 240, 300]),
        )
    ):
        ax = fig.add_subplot(plots[0, col])
        select = seconds <= ticks[-1]
        ax.plot(
            seconds[select],
            blood[select],
            "o-",
            color="#bd501f",
            ms=5,
            lw=2,
            clip_on=False,
            zorder=3,
        )
        ax.set(
            xlim=(0, ticks[-1]),
            xticks=ticks,
            ylim=(0, 4.2),
            yticks=range(5),
            xlabel="Time (s)",
            ylabel="Blood mean (nM)",
        )
        ax.set_title(title, fontsize=12, weight="bold", loc="left", pad=10)
        ax.grid(axis="y", color="#e1e7ed", lw=0.85)
        ax.tick_params(length=0, pad=5)
    fig.text(
        0.06,
        0.025,
        "Points show saved snapshots. Means use tissue blood volume across the full grid and exclude resolved vessel lumens.",
        fontsize=9,
        color="#40556a",
    )
    save(fig, out, "loading")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "reports", type=Path, help="contains 0nM and 4nM report directories"
    )
    parser.add_argument("output", type=Path)
    parser.add_argument(
        "--loading",
        action="store_true",
        help="also read the loading report and plot the first 300 seconds",
    )
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    comparison(args.reports, args.output)
    if args.loading:
        loading(args.reports, args.output)

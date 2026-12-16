# /// script
# requires-python = ">=3.12"
# dependencies = ["matplotlib>=3.9", "numpy>=2", "zarr>=3.1,<4"]
# ///
"""Plot ROI snapshots and optional half-hourly whole-box means from saved CSVs."""

import argparse
import csv
import json
from pathlib import Path

import matplotlib.pyplot as plt
import numpy as np
from hcc_tree_report import sha256, summary_axes


def read_rows(path):
    with path.open(newline="") as stream:
        return [{k: float(v) for k, v in row.items()} for row in csv.DictReader(stream)]


def exposure(ax, rows, delivery):
    if delivery is not None:
        times = np.array([r["time_s"] for r in delivery])
        if not np.array_equal(times, np.arange(0, rows[-1]["time_s"] + 1, 1800)):
            raise ValueError(
                "Expected half-hourly whole-box means through the final ROI snapshot"
            )
        ax.plot(
            times / 86400,
            [r["blood_mean_nM"] for r in delivery],
            color="#80a1c0",
            linewidth=1,
            label="Whole box · every 30 min",
        )
    ax.plot(
        [r["day"] for r in rows],
        [r["blood_lenvatinib_nM"] for r in rows],
        marker="o",
        markersize=3,
        linestyle="none",
        color="#005c4a",
        label="ROI · saved snapshots",
        clip_on=False,
        zorder=3,
    )
    ax.autoscale(axis="y")
    ax.set_ylim(0, ax.get_ylim()[1] * 1.15)
    ax.legend(loc="upper center", frameon=False, fontsize=9, ncol=2)


def plot_summary(timecourse, output, delivery_csv=None):
    rows = read_rows(timecourse)
    delivery = read_rows(delivery_csv) if delivery_csv else None
    fig, axes = summary_axes(rows)
    try:
        exposure(axes[1], rows, delivery)
        fig.savefig(output, dpi=180)
    finally:
        plt.close(fig)
    provenance = {
        "script_sha256": sha256(Path(__file__)),
        "shared_helper_sha256": sha256(Path(__file__).with_name("hcc_tree_report.py")),
        "timecourse_sha256": sha256(timecourse),
        "delivery_sha256": sha256(delivery_csv) if delivery_csv else None,
        "figure_sha256": sha256(output),
        "roi_snapshots": len(rows),
        "whole_box_samples": len(delivery) if delivery else 0,
    }
    output.with_suffix(".json").write_text(json.dumps(provenance, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("timecourse", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--delivery-csv", type=Path)
    args = parser.parse_args()
    plot_summary(args.timecourse, args.output, args.delivery_csv)

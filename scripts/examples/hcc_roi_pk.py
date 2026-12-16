# /// script
# requires-python = ">=3.12"
# dependencies = ["matplotlib>=3.9", "numpy>=2"]
# ///
"""Plot the simulated plasma inputs of a 28-day HCC simulation.

uv run scripts/examples/hcc_roi_pk.py INPUTS REPORTS
"""

import argparse
import json
from pathlib import Path

import matplotlib.pyplot as plt
import numpy as np


def profile(inputs, output):
    driver = json.loads((inputs / "pk/driver.json").read_text())
    study = json.loads((inputs / "global.study.json").read_text())
    data = np.genfromtxt(inputs / "pk/profile.csv", names=True, delimiter=",")
    inflows = {
        v["tag"]: np.asarray(v["points"])
        for v in study["voxel"]["inflow"]
        if v["field"] == "lenvatinib"
    }
    times = data["time_s"]
    doses = [e["time_s"] for e in driver["oral"]["events"]]
    if not np.array_equal(doses, np.arange(28) * 86400) or times[-1] != 28 * 86400:
        raise ValueError("Expected 28 daily doses and a complete 28-day profile")
    fig = plt.figure(figsize=(11, 6.6))
    layout = fig.add_gridspec(
        2, 2, left=0.08, right=0.97, top=0.8, bottom=0.13, hspace=0.58, wspace=0.23
    )
    all_days = fig.add_subplot(layout[0, :])
    daily = [fig.add_subplot(layout[1, col]) for col in range(2)]
    peak = 0
    for tag, label, colour in (
        ("A_root", "Arterial (Car)", "#b44831"),
        ("P_root", "Portal (Cpo)", "#176c91"),
    ):
        values = data[driver["root_free_plasma_mM"][tag] + "_mM"]
        if not np.array_equal(inflows[tag], np.column_stack((times, values))):
            raise ValueError(f"{tag} profile differs from global study input")
        nm = values * 1e6
        peak = max(peak, float(nm.max()))
        all_days.plot(times / 86400, nm, color=colour, lw=1.3, label=label)
        for ax, start in zip(daily, [doses[0], doses[-1]], strict=True):
            choose = (times >= start) & (times <= start + 86400)
            ax.plot((times[choose] - start) / 3600, nm[choose], color=colour, lw=2)
    all_days.set(xlim=(0, 28), xticks=range(0, 29, 2), xlabel="Time (days)")
    for ax, title in zip(daily, ["First dose", "Day 28 dose"], strict=True):
        ax.set(xlim=(0, 24), xticks=range(0, 25, 4), xlabel="Time after dose (h)")
        ax.set_title(title, fontsize=12, weight="bold", loc="left", color="#162f48")
    for ax in [all_days, *daily]:
        ax.set(ylabel="Unbound drug (nM)", ylim=(0, peak * 1.08))
        ax.spines[["top", "right"]].set_visible(False)
        ax.spines[["left", "bottom"]].set_color("#99a8b8")
        ax.tick_params(length=0, pad=5, colors="#40556a")
        ax.grid(axis="y", color="#e1e7ed")
    fig.text(
        0.08,
        0.925,
        "Lenvatinib at the liver inlets",
        fontsize=19,
        weight="bold",
        color="#162f48",
    )
    fig.text(
        0.08,
        0.868,
        f"{driver['oral']['dose_mg']:g} mg orally once daily   /   Simulated free plasma concentrations sampled every {driver['sample_s']} s",
        color="#40556a",
    )
    fig.legend(
        *all_days.get_legend_handles_labels(),
        loc="upper right",
        bbox_to_anchor=(0.98, 0.97),
        ncols=2,
        frameon=False,
    )
    fig.text(
        0.08,
        0.022,
        "The arterial and portal profiles drive transport in the full liver box. The tumour region receives sampled tissue blood concentrations.",
        fontsize=9,
        color="#40556a",
    )
    output.mkdir(parents=True, exist_ok=True)
    fig.savefig(output / "pk.png", dpi=180)
    plt.rcParams["svg.hashsalt"] = "hcc-pk-inlets"
    svg = output / "pk.svg"
    fig.savefig(svg, metadata={"Date": None})
    svg.write_text(
        "\n".join(line.rstrip() for line in svg.read_text().splitlines()) + "\n"
    )
    plt.close(fig)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", type=Path)
    parser.add_argument("reports", type=Path)
    args = parser.parse_args()
    profile(args.inputs, args.reports)

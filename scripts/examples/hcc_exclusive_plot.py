"""Plot the output of hcc_exclusive_report.mjs without recomputing kinetics."""

import argparse
import json
from pathlib import Path

import matplotlib.pyplot as plt


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    data = json.loads((args.report / "reference.json").read_text())
    rows = data["rows"]
    plt.rcParams["svg.hashsalt"] = "voxstrata-hcc-exclusive"
    fig, axis = plt.subplots(figsize=(8, 4.5), layout="constrained")
    for key, label, color, style in [
        ("sensitive", "Sensitive", "#db6737", "-"),
        ("resistant", "Resistant", "#674692", "-"),
        ("dead", "Retained dead", "#494949", "-"),
        ("viable", "Viable total", "#3766ac", "--"),
        ("vacant", "Cleared patch volume", "#75b9e6", ":"),
    ]:
        axis.step(
            [row["day"] for row in rows],
            [row[key + "_mm3"] for row in rows],
            where="post",
            label=label,
            color=color,
            linestyle=style,
            linewidth=1.8,
        )
    axis.set(
        xlabel="Time (days)",
        ylabel="Volume (mm³)",
        title="Exclusive HCC: illustrative 4 nM convection, seed 42",
        xlim=(0, rows[-1]["day"]),
        ylim=(0, None),
    )
    axis.spines[["right", "top"]].set_visible(False)
    axis.grid(alpha=0.2)
    axis.legend(frameon=False, ncol=2)
    svg = args.report / "timecourses.svg"
    fig.savefig(svg, metadata={"Date": None})
    svg.write_text(
        "\n".join(line.rstrip() for line in svg.read_text().splitlines()) + "\n"
    )
    fig.savefig(args.report / "timecourses.png", dpi=160)
    plt.close(fig)


if __name__ == "__main__":
    main()

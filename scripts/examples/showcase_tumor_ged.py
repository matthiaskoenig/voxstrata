# /// script
# requires-python = ">=3.12"
# dependencies = ["matplotlib>=3.9", "numpy>=2", "zarr>=3.1,<4"]
# ///
"""Gadoxetate in tumor and in healthy liver, from a combined HCC run.

uv run scripts/examples/showcase_tumor_ged.py STORE OUT_PREFIX

STORE is the `result.zarr` of a run of the `hcc_ged` study, enriched by
`scripts/examples/hcc_tree_report.py` so that it carries `fields/cells.state`.
Writes OUT_PREFIX.csv, OUT_PREFIX.svg and OUT_PREFIX.png: at every output time the mean
hepatocyte gadoxetate and the mean T1-weighted signal of viable tumor and of
healthy liver, and their ratios. Nothing is recomputed: both come from the
saved images.
"""

import argparse
import csv
import json
import sys
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np
import zarr

LIVER, SENSITIVE, RESISTANT = 0, 1, 2
#: A block of the MRI level counts as tumor or as liver above these shares.
TUMOR_SHARE, LIVER_SHARE = 0.8, 0.95


def blocks(state: np.ndarray, shape: tuple[int, int, int]) -> np.ndarray:
    """`state` reshaped into the blocks of an image of `shape`, padded with NaN."""
    step = tuple(-(-s // t) for s, t in zip(state.shape, shape, strict=True))
    if len(set(step)) != 1:
        raise ValueError(f"the MRI level is not one factor of the grid: {step}")
    k = step[0]
    cut = state[: shape[0] * k, : shape[1] * k, : shape[2] * k].astype(float)
    pad = [(0, s * k - c) for s, c in zip(shape, cut.shape, strict=True)]
    return np.pad(cut, pad, constant_values=np.nan).reshape(
        shape[0], k, shape[1], k, shape[2], k
    )


def rows(store: Path) -> list[dict[str, float]]:
    """One row per output time, from the store's saved images alone."""
    root = zarr.open_group(store, mode="r")
    times = root.attrs["voxstrata"]["times"]
    states, cells = root["fields/cells.state/0"], root["fields/cells.ged/0"]
    # The MRI is made at one level only (`voxel.mri.level`); the others are empty.
    study = json.loads((Path(store) / "inputs/study.resolved.json").read_text())
    level = study.get("voxel", {}).get("mri", {}).get("level")
    mri = None if level is None else root[f"fields/mri/{level}"]
    share = None
    if mri is not None:
        parts = blocks(states[0], mri.shape[1:])
        tumor = np.nanmean(
            ((parts == SENSITIVE) | (parts == RESISTANT)).astype(float), axis=(1, 3, 5)
        )
        liver = np.nanmean((parts == LIVER).astype(float), axis=(1, 3, 5))
        share = (tumor > TUMOR_SHARE, liver > LIVER_SHARE)
    out = []
    for i, t in enumerate(times):
        state, cell = states[i], cells[i]
        is_tumor = (state == SENSITIVE) | (state == RESISTANT)
        row = {
            "time_s": float(t),
            "minute": float(t) / 60.0,
            "liver_cells_mM": float(np.nanmean(cell[state == LIVER])),
            "tumor_cells_mM": float(np.nanmean(cell[is_tumor])),
        }
        if share is not None:
            signal = mri[i]
            row["liver_signal"] = float(np.nanmean(signal[share[1]]))
            row["tumor_signal"] = float(np.nanmean(signal[share[0]]))
        for name in ("cells_mM", "signal"):
            if f"liver_{name}" in row:
                base = row[f"liver_{name}"]
                row[f"{name}_ratio"] = row[f"tumor_{name}"] / base if base else np.nan
        out.append(row)
    return out


def plot(data: list[dict[str, float]], path: Path) -> None:
    """The two concentrations beside the two signals, over the acquisition."""
    minute = [r["minute"] for r in data]
    signal = "liver_signal" in data[0]
    figure, axes = plt.subplots(
        1, 2 if signal else 1, figsize=(9 if signal else 5, 3.6)
    )
    axes = np.atleast_1d(axes)
    for key, label, colour in (
        ("liver_cells_mM", "healthy liver", "#657486"),
        ("tumor_cells_mM", "viable tumor", "#db6737"),
    ):
        axes[0].plot(minute, [r[key] for r in data], label=label, color=colour)
    axes[0].set_ylabel("hepatocyte gadoxetate (mM)")
    if signal:
        for key, label, colour in (
            ("liver_signal", "healthy liver", "#657486"),
            ("tumor_signal", "viable tumor", "#db6737"),
        ):
            axes[1].plot(minute, [r[key] for r in data], label=label, color=colour)
        axes[1].set_ylabel("T1-weighted signal")
    for ax in axes:
        ax.set_xlabel("time (min)")
        ax.legend(frameon=False, fontsize=9)
        ax.spines[["top", "right"]].set_visible(False)
    figure.tight_layout()
    figure.savefig(path)
    plt.close(figure)


def main() -> int:
    """Write the table and the figure beside each other."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path, help="a result.zarr with cells.state")
    parser.add_argument("prefix", type=Path, help="the output path without a suffix")
    args = parser.parse_args()
    data = rows(args.store)
    args.prefix.parent.mkdir(parents=True, exist_ok=True)
    with args.prefix.with_suffix(".csv").open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(data[0]))
        writer.writeheader()
        writer.writerows(data)
    # the vector figure for the page, the raster one for a slide
    for suffix in (".svg", ".png"):
        plot(data, args.prefix.with_suffix(suffix))
    last = data[-1]
    print(
        f"at {last['minute']:.0f} min: hepatocyte gadoxetate "
        f"{last['tumor_cells_mM']:.4f} mM in tumor against "
        f"{last['liver_cells_mM']:.4f} mM in liver "
        f"({last['cells_mM_ratio']:.2f} times)"
    )
    if "signal_ratio" in last:
        print(f"the T1-weighted signal is {last['signal_ratio']:.2f} times the liver's")
    return 0


if __name__ == "__main__":
    sys.exit(main())

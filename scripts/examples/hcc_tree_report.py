# /// script
# requires-python = ">=3.12"
# dependencies = ["matplotlib>=3.9", "numpy>=2", "zarr>=3.1,<4"]
# ///
"""Enrich a native exclusive/1 HCC run for the voxel viewer.

uv run scripts/examples/hcc_tree_report.py RUN NEW_REPORT_DIR

RUN contains result.zarr, exclusive/ and exclusive.jsonl. The report keeps the
native arrays intact. No kinetics are integrated here.
"""

import argparse
import csv
import hashlib
import json
import shutil
from copy import deepcopy
from pathlib import Path

import numpy as np
import zarr

PHASES = ("liver", "sensitive", "resistant", "dead", "vacant")
CATEGORIES = [
    {"label": label, "color": color, "hidden": hidden}
    for label, color, hidden in (
        ("Liver", "#657486", True),
        ("Sensitive", "#db6737", False),
        ("Resistant", "#674692", False),
        ("Dead", "#494949", False),
        ("Cleared", "#a7dafa", True),
    )
]
SIDECARS = {
    "state": ("state.u8", "u1"),
    "cell_id": ("cell_id.u32", "<u4"),
    "parent": ("parent_id.u32", "<u4"),
    "clone": ("clone_id.u32", "<u4"),
    "birth_s": ("birth_s.f64", "<f8"),
}
FRACTIONS = {
    "blood": "Perfused blood in tissue",
    "lumen": "Resolved vessel lumen",
    "tissue": "Nonvascular tissue space including cleared patches",
    "liver": "Healthy liver",
    "sensitive": "Drug-sensitive tumour",
    "resistant": "Drug-resistant tumour",
    "dead": "Retained dead tissue",
    "vacant": "Interstitial fluid in cleared patches",
}


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def read_frame(directory, shape):
    frame = {}
    for key, (name, dtype) in SIDECARS.items():
        path = directory / name
        if path.stat().st_size != np.prod(shape) * np.dtype(dtype).itemsize:
            raise ValueError(f"Incorrect frame size in {path}")
        frame[key] = np.fromfile(path, dtype).reshape(shape)
    return frame


def replay(frame, event):
    """Check that the event log reproduces the exact native lineage."""
    i = event["target"]
    if (
        not 0 <= i < frame["state"].size
        or frame["state"].flat[i] != event["from"]
        or frame["cell_id"].flat[i] != event["previousId"]
    ):
        raise ValueError(f"Inconsistent event {event}")
    frame["state"].flat[i] = event["to"]
    frame["cell_id"].flat[i] = event["cellId"]
    frame["parent"].flat[i] = event["parentId"]
    frame["clone"].flat[i] = 0 if event["to"] == 4 else event["clone"]
    if event["source"] != i:
        frame["birth_s"].flat[i] = event["time"]
    elif event["to"] == 4:
        frame["birth_s"].flat[i] = 0


def frames(store, shape, times):
    with (store / "exclusive.jsonl").open() as stream:
        events = map(json.loads, stream)
        event = next(events, None)
        previous = None
        for index, seconds in enumerate(times):
            current = read_frame(store / "exclusive" / str(index), shape)
            count = 0
            while event and event["appliedS"] <= seconds:
                if previous is None or event["appliedS"] <= times[index - 1]:
                    raise ValueError(f"Unexpected event time {event}")
                replay(previous, event)
                count += 1
                event = next(events, None)
            if previous is not None:
                for key in current:
                    if not np.array_equal(previous[key], current[key]):
                        raise ValueError(
                            f"Event replay disagrees at frame {index}, {key}"
                        )
            yield current, count
            previous = current
        if event:
            raise ValueError("Events extend beyond the final output")


def fractions(theta, phi, state):
    if np.any((state >= len(PHASES)) & (state != 255)) or not np.array_equal(
        state == 255, theta == 0
    ):
        raise ValueError("Invalid tissue state or lumen mask")
    tissue = (1 - phi) * theta
    return {
        "blood": phi * theta,
        "lumen": 1 - theta,
        "tissue": tissue,
        **{name: tissue * (state == code) for code, name in enumerate(PHASES)},
    }


def block_sum(values, width):
    for axis, size in enumerate(values.shape):
        values = np.add.reduceat(values, np.arange(0, size, width), axis=axis)
    return values


def pyramid(parts, level):
    width = 2**level
    size = block_sum(np.ones_like(parts["blood"]), width)
    means = {k: block_sum(v, width) / size for k, v in parts.items()}
    codes = np.argmax([means[k] for k in PHASES], axis=0)
    yield "state", np.where(means["tissue"] > 0, codes, np.nan)
    for key, mean in means.items():
        yield "f_voxel_" + key, mean


def add_image(root, template, key, description, phi):
    name = "cells." + key
    ome = deepcopy(template.attrs["ome"])
    scale = ome["multiscales"][0]
    scale["name"] = name
    # Identifiers have no meaningful block average. Expose only their native grid.
    lineage = key in SIDECARS and key != "state"
    if lineage:
        scale["datasets"] = scale["datasets"][:1]
    inputs = [
        {"name": "exclusive/*/state.u8", "compartment": None, "role": "patch state"}
    ]
    parameters = []
    if lineage:
        method = f"Float32 preview of exclusive/*/{SIDECARS[key][0]}. Exact values in diagnostics/{key}."
        inputs = [{"name": SIDECARS[key][0], "compartment": None, "role": description}]
    else:
        inputs.append(
            {"name": "tissue_fraction", "compartment": None, "role": "tissue share"}
        )
        if key == "state":
            method = "Dominant nonvascular volume per block. Ties use the lowest code. Pure lumen is masked."
        else:
            method = (
                "For tissue fraction theta, blood = phi * theta, lumen = 1 - theta, "
                "tissue = (1 - phi) * theta. Each patch phase receives the tissue "
                "share where its state is active. Block means include every voxel."
            )
            parameters = [
                {
                    "name": "phi",
                    "value": phi,
                    "units": "",
                    "source": {"citation": "Study lenvatinib porosity", "doi": None},
                }
            ]
    info = {
        "long_name": description,
        "units": "s" if key == "birth_s" else "",
        "kind": "cell_state",
        "description": description + ". " + method,
        "derivation": {
            "method": method,
            "inputs": inputs,
            "parameters": parameters,
            "level": None,
        },
    }
    attrs = {"ome": ome, "voxstrata": info}
    if key == "state":
        attrs["display"] = {"categories": CATEGORIES}
    elif lineage:
        attrs["display"] = {"nearest": True}
    group = root["fields"].create_group(name, attributes=attrs)
    for dataset in scale["datasets"]:
        path = dataset["path"]
        source = template[path]
        yield group.create_array(
            path,
            shape=source.shape,
            chunks=source.chunks,
            shards=source.shards,
            dimension_names=("t", "z", "y", "x"),
            dtype="f4",
            fill_value=np.nan,
            compressors=[zarr.codecs.ZstdCodec(level=3)],
        )


def row(seconds, count, parts, voxel_mm3, drug):
    result = {"time_s": seconds, "day": seconds / 86400, "events": count}
    for name, part in parts.items():
        result[name + "_mm3"] = part.sum() * voxel_mm3
        result[name + "_fraction"] = part.mean()
    result["viable_mm3"] = result["sensitive_mm3"] + result["resistant_mm3"]
    blood = parts["blood"]
    wet = blood > 0
    if not np.isfinite(drug[wet]).all():
        raise ValueError("Missing lenvatinib in perfused tissue")
    result["blood_lenvatinib_nM"] = 1e6 * np.average(drug[wet], weights=blood[wet])
    return result


def enrich(store):
    root = zarr.open_group(store, mode="r+")
    meta = root.attrs["voxstrata"]
    if (
        meta["contract"] != "result/5"
        or (store / "exclusive/version").read_text().strip() != "exclusive/1"
    ):
        raise ValueError("Expected result/5 and exclusive/1")
    study = json.loads((store / "inputs/study.resolved.json").read_text())
    phi = next(
        field["porosity"] for field in study["fields"] if field["id"] == "lenvatinib"
    )
    template = root["fields/lenvatinib"]
    times = meta["times"]
    theta = root["properties/tissue_fraction/0"][:].astype(float)
    if (
        not 0 < phi < 1
        or not np.all((theta >= 0) & (theta <= 1))
        or not theta.any()
        or theta.shape != tuple(reversed(meta["grid"]["dims"]))
        or template["0"].shape != (len(times), *theta.shape)
    ):
        raise ValueError("Invalid porosity, tissue fraction or grid")
    voxel_mm3 = (meta["grid"]["voxel_um"] / 1000) ** 3
    labels = {
        "state": "Exclusive tissue state",
        **{
            "f_voxel_" + key: label + " (fraction of voxel)"
            for key, label in FRACTIONS.items()
        },
        "cell_id": "Cell ID",
        "parent": "Parent cell ID",
        "clone": "Founder clone ID",
        "birth_s": "Birth time",
    }
    images = {
        key: list(add_image(root, template, key, label, phi))
        for key, label in labels.items()
    }
    diagnostics = root.create_group(
        "diagnostics",
        attributes={
            "version": "exclusive/1",
            "categories": CATEGORIES,
            "voxel_order": "x-fastest",
        },
    )
    exact = {
        k: diagnostics.create_array(
            k,
            shape=template["0"].shape,
            chunks=(1, *theta.shape),
            dimension_names=("t", "z", "y", "x"),
            dtype=dtype,
        )
        for k, (_, dtype) in SIDECARS.items()
        if k != "state"
    }
    ranges = {a.path: [] for arrays in images.values() for a in arrays}
    rows = []
    drug = template["0"]
    for i, (frame, count) in enumerate(frames(store, theta.shape, times)):
        parts = fractions(theta, phi, frame["state"])
        rows.append(row(times[i], count, parts, voxel_mm3, drug[i]))
        for key, array in exact.items():
            array[i] = frame[key]
        for level in range(len(images["state"])):
            values = dict(pyramid(parts, level))
            if level == 0:
                values.update({k: np.where(theta > 0, frame[k], np.nan) for k in exact})
            for key, data in values.items():
                target = images[key][level]
                data = data.astype("f4")
                target[i] = data
                ranges[target.path].append(
                    [float(np.nanmin(data)), float(np.nanmax(data))]
                )
    for arrays in images.values():
        for array in arrays:
            array.attrs["range"] = ranges[array.path]
    meta["fields"] += ["cells." + k for k in labels]
    root.attrs["voxstrata"] = meta
    return rows, meta.get("provenance", {})


def summary_axes(rows):
    import matplotlib.pyplot as plt

    fig, axes = plt.subplots(1, 2, figsize=(10, 4), layout="constrained")
    days = [r["day"] for r in rows]
    for key, label, color in [
        ("viable", "Viable total", "#24598d"),
        ("sensitive", "Sensitive", "#db6737"),
        ("resistant", "Resistant", "#674692"),
        ("dead", "Retained dead", "#494949"),
        ("vacant", "Cleared", "#3594bd"),
    ]:
        axes[0].plot(
            days, [r[key + "_mm3"] for r in rows], ".-", color=color, label=label
        )
    axes[0].set(title="Patch volumes", ylabel="Volume (mm³)")
    axes[0].legend(frameon=False, fontsize=9)
    axes[1].set(title="Perfused tissue blood", ylabel="Mean lenvatinib (nM)")
    for ax in axes:
        ax.set_xlabel("Time (days)")
        ax.set_ylim(bottom=0)
        # Keep a zero-dose trace visible above the axis spine.
        for line in ax.lines:
            line.set_zorder(3)
            line.set_clip_on(False)
        ax.grid(axis="y", alpha=0.25)
        ax.spines[["top", "right"]].set_visible(False)
    return fig, axes


def plot(rows, path):
    import matplotlib.pyplot as plt

    fig, axes = summary_axes(rows)
    axes[1].plot(
        [r["day"] for r in rows],
        [r["blood_lenvatinib_nM"] for r in rows],
        ".-",
        color="#067563",
        zorder=3,
        clip_on=False,
    )
    axes[1].autoscale(axis="y")
    axes[1].set_ylim(bottom=0)
    fig.savefig(path, dpi=180)
    plt.close(fig)


def report(run, output):
    if any(
        (run / item).resolve() in output.resolve().parents
        for item in ("result.zarr", "exclusive")
    ):
        raise ValueError("Choose a report directory outside the input arrays")
    output.mkdir(parents=True)
    store = output / "result.zarr"
    shutil.copytree(run / "result.zarr", store)
    shutil.copytree(run / "exclusive", store / "exclusive")
    shutil.copyfile(run / "exclusive.jsonl", store / "exclusive.jsonl")
    manifest = {
        "script_sha256": sha256(Path(__file__)),
        "input_sha256": {
            str(p.relative_to(store)): sha256(p)
            for p in sorted(store.rglob("*"))
            if p.is_file()
        },
        "method": (
            "Exclusive patch states are checked against appliedS events. Fixed vascular perfusion. "
            "Blood and lumen are distinct. Cleared volume is interstitial fluid. "
            "Fraction means use total box volume. Tissue is the sum of all five patch phases. "
            "Lenvatinib is weighted by tissue blood volume, excluding resolved lumen."
        ),
    }
    rows, provenance = enrich(store)
    if "runtimes" in provenance:
        manifest["native_runtimes"] = provenance["runtimes"]
    if (run / "summary.json").is_file():
        summary = output / "summary.json"
        shutil.copyfile(run / "summary.json", summary)
        manifest["native_summary_sha256"] = sha256(summary)
    (store / "hcc-report.json").write_text(json.dumps(manifest, indent=2) + "\n")
    with (output / "timecourse.csv").open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0])
        writer.writeheader()
        writer.writerows(rows)
    plot(rows, output / "summary.png")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    report(args.run, args.output)

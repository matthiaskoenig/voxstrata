# /// script
# requires-python = ">=3.12"
# dependencies = ["matplotlib>=3.9", "numpy>=2", "zarr>=3.1,<4"]
# ///
"""Enrich an exclusive HCC cellular region driven by a coarser vascular run.

uv run scripts/examples/hcc_roi_report.py RUN REPORT_DIR --global-store GLOBAL/result.zarr

The region has its own tissue geometry and cellular states. It has no separate
transport solve. Vessel geometry and lumen values come from the global run.
"""

import argparse
import csv
import json
import shutil
from copy import deepcopy
from pathlib import Path

import numpy as np
import zarr
from hcc_roi_summary import plot_summary
from hcc_roi_totals import add_totals
from hcc_tree_report import (
    CATEGORIES,
    FRACTIONS,
    PHASES,
    SIDECARS,
    add_image,
    block_sum,
    replay,
    sha256,
)


def mapped(directory, key, shape, mode="r"):
    filename, dtype = SIDECARS[key]
    path = directory / filename
    if path.stat().st_size != np.prod(shape) * np.dtype(dtype).itemsize:
        raise ValueError(f"Incorrect size for {path}")
    return np.memmap(path, dtype=dtype, shape=shape, mode=mode)


def snapshots(run, shape, times):
    """Update a single copy-on-write frame, preserving all native files."""
    base = run / "exclusive"
    frame = {key: mapped(base / "0", key, shape, "c") for key in SIDECARS}
    with (run / "exclusive.jsonl").open() as stream:
        events = map(json.loads, stream)
        event = next(events, None)
        last_applied = 0
        for i, t in enumerate(times):
            count = 0
            while event is not None and event["appliedS"] <= t:
                if i == 0 or event["appliedS"] < last_applied:
                    raise ValueError("Invalid event ordering")
                replay(frame, event)
                last_applied = event["appliedS"]
                event = next(events, None)
                count += 1
            if i:
                keys = SIDECARS if i == len(times) - 1 else ("state",)
                for key in keys:
                    original = mapped(base / str(i), key, shape)
                    if not np.array_equal(frame[key], original):
                        raise ValueError(f"Event replay disagrees at frame {i}, {key}")
            yield frame, count
        if event is not None:
            raise ValueError("Unapplied events beyond final snapshot")


def copy_vessels(root, source, times):
    """Select vessel samples by absolute seconds instead of ROI frame number."""
    indices = {t: i for i, t in enumerate(source.attrs["voxstrata"]["times"])}
    if not all(t in indices for t in times):
        raise ValueError("Global store lacks an exact ROI snapshot time")
    vessels = source["vessels"]
    target = root.create_group("vessels", attributes=dict(vessels.attrs))
    for key in ("start", "end", "tree", "radius", "flow", "lenvatinib"):
        a = vessels[key]
        timed = key == "lenvatinib"
        b = target.create_array(
            key,
            shape=(len(times), a.shape[1]) if timed else a.shape,
            chunks=a.chunks,
            dtype=a.dtype,
            fill_value=a.fill_value,
            dimension_names=a.metadata.dimension_names,
            attributes=dict(a.attrs),
            compressors=[zarr.codecs.ZstdCodec(level=3)],
        )
        if timed:
            for i, t in enumerate(times):
                b[i] = a[indices[t]]
        else:
            b[:] = a[:]


def fixed_blood(root, phi):
    template = root["properties/tissue_fraction"]
    name = "cells.f_voxel_blood"
    ome = deepcopy(template.attrs["ome"])
    scale = ome["multiscales"][0]
    scale["name"] = name
    info = {
        "long_name": "Perfused tissue blood fraction",
        "units": "",
        "kind": "property",
        "description": "Porous blood occupies a fixed fraction of tissue, excluding vessel lumen and independent of cell death and clearance.",
        "derivation": {
            "method": "Tissue fraction multiplied by blood porosity.",
            "inputs": [
                {
                    "name": "tissue_fraction",
                    "compartment": None,
                    "role": "local tissue share",
                }
            ],
            "parameters": [
                {
                    "name": "porosity",
                    "value": phi,
                    "units": "",
                    "source": {"citation": "ROI study", "doi": None},
                }
            ],
            "level": None,
        },
    }
    group = root["properties"].create_group(
        name, attributes={"ome": ome, "voxstrata": info}
    )
    for dataset in scale["datasets"]:
        path = dataset["path"]
        original = template[path]
        values = original[:] * phi
        group.create_array(
            path,
            data=values,
            chunks=original.chunks,
            shards=original.shards,
            dimension_names=("z", "y", "x"),
            fill_value=np.nan,
            attributes={"range": [float(values.min()), float(values.max())]},
            compressors=[zarr.codecs.ZstdCodec(level=3)],
        )
    return name


def halve(data):
    """Sum a 2³ block, retaining partial blocks on odd-sized boundaries."""
    if any(n % 2 for n in data.shape):
        return block_sum(data, 2)
    # Pair whole contiguous planes first, then rows and columns. Avoid a
    # strided reduceat through the entire native 440 x 360 x 280 frame.
    planes = data[::2] + data[1::2]
    rows = planes[:, ::2] + planes[:, 1::2]
    return rows[:, :, ::2] + rows[:, :, 1::2]


def write_images(images, ranges, i, state, theta, phi, counts):
    """One full-size phase at a time. Only coarse levels keep running maxima."""

    def put(key, level, values):
        a = images[key][level]
        a[i] = values
        ranges[a.path].append([float(np.nanmin(values)), float(np.nanmax(values))])

    put("state", 0, np.where(state == 255, np.float32(np.nan), state))
    best = [np.zeros(c.shape, dtype="f4") for c in counts]
    winner = [np.full(c.shape, np.nan, dtype="f4") for c in counts]
    totals = {}
    for code, phase in enumerate(PHASES):
        # Theta comes from a 64-point geometry mask. Compare sums before
        # multiplying by 1 - phi so exactly equal volumes have stable ties.
        raw = np.where(state == code, theta, np.float32(0))
        totals[phase] = float(raw.sum(dtype=float)) * (1 - phi)
        key = "f_voxel_" + phase
        put(key, 0, raw * (1 - phi))
        for k, count in enumerate(counts):
            raw = halve(raw)
            larger = raw > best[k]
            winner[k][larger] = code
            np.maximum(best[k], raw, out=best[k])
            put(key, k + 1, raw * (1 - phi) / count)
    for k, values in enumerate(winner):
        put("state", k + 1, values)
    return totals


def enrich(root, run, summary):
    meta = root.attrs["voxstrata"]
    times = meta["times"]
    phi = summary["porosity"]
    template = root["fields/lenvatinib"]
    drug = template["0"]
    theta = root["properties/tissue_fraction/0"][:]
    if (
        theta.shape != tuple(reversed(meta["grid"]["dims"]))
        or drug.shape != (len(times), *theta.shape)
        or not 0 < phi < 1
        or not np.all((theta >= 0) & (theta <= 1))
        or not theta.any()
    ):
        raise ValueError("Inconsistent region geometry or porosity")
    wet = theta > 0
    tissue = float(theta.sum(dtype=float))
    volume = (meta["grid"]["voxel_um"] / 1000) ** 3
    labels = {
        "state": "Exclusive tissue state",
        **{"f_voxel_" + k: FRACTIONS[k] + " (fraction of voxel)" for k in PHASES},
    }
    images = {
        k: list(add_image(root, template, k, label, phi)) for k, label in labels.items()
    }
    ranges = {a.path: [] for arrays in images.values() for a in arrays}
    counts = []
    for k in range(1, len(images["state"])):
        # Product of per-axis lengths avoids a full-grid temporary.
        extents = [np.minimum(2**k, n - np.arange(0, n, 2**k)) for n in theta.shape]
        counts.append(np.einsum("i,j,k->ijk", *extents).astype("f4"))
    diagnostics = root.create_group(
        "diagnostics",
        attributes={
            "version": "exclusive/1",
            "voxel_order": "x-fastest",
            "categories": CATEGORIES,
            "method": "Initial native lineage with events applied at appliedS, verified against final native lineage.",
        },
    )
    exact = {
        k: diagnostics.create_array(
            k,
            shape=drug.shape,
            chunks=(1, min(8, theta.shape[0]), *theta.shape[1:]),
            dtype=dtype,
            dimension_names=("t", "z", "y", "x"),
            compressors=[
                zarr.codecs.BloscCodec(cname="zstd", clevel=3, shuffle="shuffle")
            ],
        )
        for k, (_, dtype) in SIDECARS.items()
        if k != "state"
    }
    meta["properties"].append(fixed_blood(root, phi))
    rows = []
    for i, (frame, events) in enumerate(snapshots(run, theta.shape, times)):
        state = frame["state"]
        if not np.array_equal(state != 255, wet) or np.any(
            (state >= len(PHASES)) & wet
        ):
            raise ValueError(f"Invalid state or lumen mask at frame {i}")
        values = drug[i]
        if np.any(~np.isfinite(values) & wet):
            raise ValueError(f"Missing sampled concentration at frame {i}")
        values[~wet] = 0
        mean = float(np.einsum("ijk,ijk->", values, theta, dtype=float)) / tissue
        del values
        totals = write_images(images, ranges, i, state, theta, phi, counts)
        if not np.isclose(sum(totals.values()), (1 - phi) * tissue, rtol=1e-12):
            raise ValueError(f"Inconsistent phase totals at frame {i}")
        totals.update(
            blood=phi * tissue, lumen=theta.size - tissue, tissue=(1 - phi) * tissue
        )
        row = {"time_s": times[i], "day": times[i] / 86400, "events": events}
        for key, amount in totals.items():
            row[key + "_mm3"] = amount * volume
            row[key + "_fraction"] = amount / theta.size
        row["viable_mm3"] = row["sensitive_mm3"] + row["resistant_mm3"]
        row["retained_mm3"] = row["viable_mm3"] + row["dead_mm3"]
        row["blood_lenvatinib_nM"] = mean * 1e6
        rows.append(row)
        for key, array in exact.items():
            array[i] = frame[key]
        print(f"Verified and wrote ROI frame {i + 1}/{len(times)}", flush=True)
    for arrays in images.values():
        for array in arrays:
            array.attrs["range"] = ranges[array.path]
    meta["fields"] += ["cells." + k for k in labels]
    root.attrs["voxstrata"] = meta
    return rows


def report(run, output, global_store, delivery_csv=None):
    summary = json.loads((run / "roi-summary.json").read_text())
    source = zarr.open_group(global_store, mode="r")
    outer = source.attrs["voxstrata"]
    native = zarr.open_group(run / "result.zarr", mode="r").attrs["voxstrata"]
    if (
        summary["version"] != "roi-result/1"
        or summary["lineage_version"] != "exclusive-snapshots/1"
        or summary["interpolation"] != "tissue_weighted_trilinear"
        or summary["source_study_sha256"]
        != outer["provenance"]["simulation"]["study"]["sha256"]
        or summary["source_grid"] != outer["grid"]
        or summary["grid"] != native["grid"]
        or summary["times"] != native["times"]
        or summary["field"] != "lenvatinib"
        or summary["full_lineage_indices"] != [0, len(native["times"]) - 1]
    ):
        raise ValueError("Incompatible ROI and global transport inputs")
    if any(p.resolve() in output.resolve().parents for p in (run, global_store)):
        raise ValueError("Choose a report directory outside the native inputs")
    output.mkdir(parents=True)
    store = output / "result.zarr"
    shutil.copytree(run / "result.zarr", store)
    shutil.copyfile(run / "exclusive.jsonl", store / "exclusive.jsonl")
    shutil.copyfile(run / "roi-summary.json", store / "roi-summary.json")
    root = zarr.open_group(store, mode="r+")
    copy_vessels(root, source, native["times"])
    info = root["fields/lenvatinib"].attrs.get("voxstrata")
    if info is not None:
        info["long_name"] = "Lenvatinib sampled from global tissue blood"
        info["description"] = (
            f"Sampled from {outer['grid']['voxel_um']:g} µm vascular transport at the saved time. "
            f"The {native['grid']['voxel_um']:g} µm cellular grid has no independent transport solve. "
            "Cells receive midpoint concentrations during each event step."
        )
        root["fields/lenvatinib"].attrs["voxstrata"] = info
    rows = enrich(root, run, summary)
    with (output / "timecourse.csv").open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    plot_summary(output / "timecourse.csv", output / "summary.png", delivery_csv)
    provenance = {
        "script_sha256": sha256(Path(__file__)),
        "shared_helper_sha256": sha256(Path(__file__).with_name("hcc_tree_report.py")),
        "source_metadata_sha256": sha256(global_store / "zarr.json"),
        "native_input_sha256": {
            str(p.relative_to(run)): sha256(p)
            for p in sorted(run.rglob("*"))
            if p.is_file()
        },
        "method": (
            "One-way coupling. The cellular region uses its own fine geometry. "
            "Tissue-weighted trilinear samples of global lenvatinib drive the cells at event-step midpoints. "
            "Displayed concentrations and vessel values use snapshot times. "
            "No flow or transport is solved on the cellular grid. "
            "Blood means weight those samples by local tissue blood volume. "
            "Physical fractions use the whole region. Tissue excludes porous blood and resolved lumen. "
            "Vacant denotes cleared interstitial volume. Retained volume includes viable and dead tumour."
        ),
    }
    (store / "hcc-roi.json").write_text(json.dumps(provenance, indent=2) + "\n")
    add_totals(output)
    return rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--global-store", type=Path, required=True)
    parser.add_argument("--delivery-csv", type=Path)
    args = parser.parse_args()
    # Limit simultaneous shard encodes on large hosts. Never hold a time series in memory.
    with zarr.config.set({"async.concurrency": 4}):
        report(args.run, args.output, args.global_store, args.delivery_csv)

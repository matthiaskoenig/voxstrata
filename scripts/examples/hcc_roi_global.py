# /// script
# requires-python = ">=3.12"
# dependencies = ["matplotlib>=3.9", "numpy>=2", "zarr>=3.1,<4"]
# ///
"""Select global vessel-tree snapshots at the cellular output times for viewing.

uv run scripts/examples/hcc_roi_global.py GLOBAL/result.zarr response.study.json REPORT
"""

import argparse
import json
import shutil
from copy import deepcopy
from pathlib import Path

import zarr
from hcc_roi_report import copy_vessels
from hcc_tree_fluxes import append_fluxes
from hcc_tree_report import sha256


def select_field(root, source, indices):
    """Preserve native samples and represent irregular times by their indices."""
    original = source["fields/lenvatinib"]
    attrs = deepcopy(dict(original.attrs))
    scale = attrs["ome"]["multiscales"][0]
    scale["axes"][0].pop("unit", None)
    for dataset in scale["datasets"]:
        for transform in dataset["coordinateTransformations"]:
            if transform["type"] == "scale":
                transform["scale"][0] = 1.0
            elif transform["type"] == "translation":
                transform["translation"][0] = 0.0
    group = root.create_group("fields/lenvatinib", attributes=attrs)
    for dataset in scale["datasets"]:
        path = dataset["path"]
        a = original[path]
        metadata = dict(a.attrs)
        metadata["range"] = [metadata["range"][i] for i in indices]
        array = group.create_array(
            path,
            shape=(len(indices), *a.shape[1:]),
            dtype=a.dtype,
            fill_value=a.fill_value,
            chunks=a.chunks,
            shards=a.shards,
            dimension_names=a.metadata.dimension_names,
            attributes=metadata,
            compressors=[zarr.codecs.ZstdCodec(level=3)],
        )
        for j, i in enumerate(indices):
            array[j] = a[i]


def report(global_store, response, output):
    times = json.loads(response.read_text())["time"]["outputs"]
    source = zarr.open_group(global_store, mode="r")
    meta = source.attrs["voxstrata"]
    if (
        meta["contract"] != "result/5"
        or meta["fields"] != ["lenvatinib"]
        or "pressure" not in meta["properties"]
        or (global_store / "roi-summary.json").exists()
    ):
        raise ValueError("Expected the native whole-box lenvatinib transport store")
    mapping = {t: i for i, t in enumerate(meta["times"])}
    if not times or sorted(set(times)) != times or not all(t in mapping for t in times):
        raise ValueError("Every response snapshot needs a matching global output")
    indices = [mapping[t] for t in times]
    if global_store.resolve() in output.resolve().parents:
        raise ValueError("Choose a report directory outside the native store")
    output.mkdir(parents=True)
    store = output / "result.zarr"
    root = zarr.open_group(store, mode="w", attributes=dict(source.attrs))
    for key in ("domain", "inputs", "properties", "totals"):
        if (global_store / key).is_dir():
            shutil.copytree(global_store / key, store / key)
    select_field(root, source, indices)
    copy_vessels(root, source, times)
    record = {
        "script_sha256": sha256(Path(__file__)),
        "shared_helper_sha256": sha256(Path(__file__).with_name("hcc_roi_report.py")),
        "source_metadata_sha256": sha256(global_store / "zarr.json"),
        "response_study_sha256": sha256(response),
        "source_times_s": meta["times"],
        "selected_indices": indices,
        "method": (
            "Display subset of the full-box transport solution. Native lenvatinib images and "
            "vessel lumen concentrations at exact response output times. Properties, original "
            "run provenance and the independent totals time series retain their native sampling. "
            "No feedback from cellular response."
        ),
        "input_sha256": {
            str(p.relative_to(store)): sha256(p)
            for p in sorted(store.rglob("*"))
            if p.is_file() and p != store / "zarr.json"
        },
    }
    meta["times"] = times
    root.attrs["voxstrata"] = meta
    (store / "hcc-report.json").write_text(json.dumps(record, indent=2) + "\n")
    append_fluxes(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("global_store", type=Path)
    parser.add_argument("response", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    report(args.global_store, args.response, args.output)

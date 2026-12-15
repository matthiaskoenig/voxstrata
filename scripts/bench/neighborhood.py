"""Measure the native cell phase and CLI wall time for matched occupancy inputs."""

import argparse
import csv
import hashlib
import json
import os
import shutil
import subprocess
import time
from pathlib import Path
from statistics import median

MODEL = (
    Path(__file__).resolve().parents[2] / "crates/voxel/tests/common/neighborhood.xml"
)
MODES = ("static", "contact", "radius")


def inputs(out, n, mode):
    scene = {
        "version": "scene/1",
        "dimension": 3,
        "units": {"length": "um"},
        "mesh": {
            "format": "avascular",
            "bounds_um": [[0, 0, 0], [2 * n] * 3],
            "voxel_um": 2,
        },
    }
    study = {
        "version": "study/1",
        "scene": "scene-30.json",
        "fields": [
            {
                "id": "ged",
                "diffusion": 1,
                "porosity": 0.2,
                "boundaries": [{"tag": "bath", "dirichlet": 1}],
            }
        ],
        "cells": {
            "model": "model.xml",
            "time_unit_s": 1,
            "split_step": 1,
            "species": [{"species": "S", "field": "ged"}],
            "volumes": {"blood": "Vb", "cells": "Vc", "voxel": "Vvoxel"},
            "parameters": [
                {"id": "adjacent", "value": 0.5},
                {"id": "phi", "value": 0.2},
            ],
        },
        "time": {"dt": 0.5, "end": 32, "outputs": [0, 32]},
        "voxel": {
            "initial_states": [
                {
                    "id": "f",
                    "center_um": [1, 1, 1],
                    "radius_um": 0.1,
                    "inside": 0.5,
                    "outside": 0.5,
                }
            ],
            "cell_outputs": ["signal", "fraction"],
        },
    }
    study["scene"] = f"scene-{n}.json"
    if mode != "static":
        study["cells"]["parameters"].pop(0)
        signal = {"occupancy": "f", "target": "adjacent", "operator": "face_contact"}
        if mode == "radius":
            signal.update(operator="radius_mean", radius_um=4)
        study["voxel"]["neighborhoods"] = [signal]
    (out / study["scene"]).write_text(json.dumps(scene))
    path = out / f"study-{n}-{mode}.json"
    path.write_text(json.dumps(study))
    return path


def run(args, n, mode, i):
    study = inputs(args.out, n, mode)
    dest = args.out / f"{n}-{mode}-{i}"
    command = [
        "taskset",
        "-c",
        args.cpus,
        args.binary,
        "run",
        study,
        "--out",
        dest,
        "--device",
        "cpu",
        "--threads",
        "4",
    ]
    with dest.with_suffix(".log").open("w") as log:
        start = time.monotonic()
        subprocess.run(command, check=True, stdout=log, stderr=subprocess.STDOUT)
        elapsed = time.monotonic() - start
    result = json.loads((dest / "summary.json").read_text())
    cells = result["cells"]
    if result["threads"]["count"] != 4 or cells["split_steps"] != 32:
        raise ValueError(f"{dest}: wrong thread or step count")
    row = dict(
        n=n,
        mode=mode,
        i=i,
        elapsed=elapsed,
        load1=os.getloadavg()[0],
        accepted=cells["steps_accepted"],
        rejected=cells["steps_rejected"],
        **result["phases"],
    )
    return row


def verify(out, rows):
    """Match all stored field chunks and solver step counts within each grid."""
    reference = None
    for row in rows:
        dest = out / f"{row['n']}-{row['mode']}-{row['i']}"
        fields = dest / "result.zarr/fields"
        chunks = {
            p.relative_to(fields): hashlib.sha256(p.read_bytes()).digest()
            for p in fields.rglob("*")
            if p.is_file() and "c" in p.relative_to(fields).parts
        }
        signature = chunks, row["accepted"], row["rejected"]
        if len(chunks) < 8 or (reference is not None and signature != reference):
            raise ValueError(f"{dest}: missing or mismatched fields or step counts")
        reference = signature


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="release voxstrata binary")
    parser.add_argument("out", type=Path, help="new output directory")
    parser.add_argument(
        "--cpus", default="0,2,4,6", help="taskset list of four physical cores"
    )
    args = parser.parse_args()
    args.binary = args.binary.resolve(strict=True)
    args.out.mkdir(parents=True)
    shutil.copyfile(MODEL, args.out / "model.xml")
    (args.out / "binary.sha256").write_text(
        hashlib.sha256(args.binary.read_bytes()).hexdigest() + "\n"
    )
    with (args.out / "timings.csv").open("w", newline="") as stream:
        writer = None
        for n in (30, 60):
            rows = []
            for i, shift in enumerate((0, 0, 1, 2)):
                for mode in MODES[shift:] + MODES[:shift]:
                    row = run(args, n, mode, i)
                    if writer is None:
                        writer = csv.DictWriter(
                            stream, fieldnames=row, lineterminator="\n"
                        )
                        writer.writeheader()
                    writer.writerow(row)
                    if i:
                        rows.append(row)
            verify(args.out, rows)
            for mode in MODES:
                group = [row for row in rows if row["mode"] == mode]
                print(
                    n,
                    mode,
                    {k: median(row[k] for row in group) for k in ("cells", "elapsed")},
                )


if __name__ == "__main__":
    main()

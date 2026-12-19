#!/usr/bin/env python3
"""Reject an incomplete or stale cube tree geometry store before it is packed for the viewer."""

import argparse
import json
from pathlib import Path

TREES = ("A", "B", "P", "V")


def _shape(store: Path, path: str) -> list[int]:
    """The shape recorded in the zarr.json of an array, the chunks are not read."""
    file = store / path / "zarr.json"
    if not file.is_file():
        raise SystemExit(f"{store}: {path} is missing")
    return json.loads(file.read_text())["shape"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path, help="the geometry.zarr directory")
    parser.add_argument(
        "--terminals", type=int, required=True, help="n of the set Cube_quad_<n>"
    )
    parser.add_argument("--commit", required=True, help="the commit of the build")
    args = parser.parse_args()
    store, n = args.store, args.terminals
    root = json.loads((store / "zarr.json").read_text())["attributes"]["voxstrata"]
    if root.get("format") != "geometry/1":
        raise SystemExit(f"{store}: format {root.get('format')}, expected geometry/1")
    provenance = root.get("provenance", {})
    if provenance.get("dirty") is not False:
        raise SystemExit(
            f"{store}: built from a dirty tree (dirty {provenance.get('dirty')})"
        )
    if provenance.get("commit") != args.commit:
        raise SystemExit(
            f"{store}: built at commit {provenance.get('commit')}, expected {args.commit}"
        )
    edges = 2 * n + 1
    for tree in TREES:
        group = f"graphs/trees.{tree}"
        if not (store / group).is_dir():
            raise SystemExit(f"{store}: tree trees.{tree} is missing")
        shape = _shape(store, f"{group}/edges/radius_um")
        if shape != [edges]:
            raise SystemExit(
                f"{store}: trees.{tree} has {shape[0]} edges, expected {edges}"
            )
    terminals = 4 * n + 4
    shape = _shape(store, "points/trees.terminals/position")
    if shape != [terminals, 3]:
        raise SystemExit(f"{store}: {shape[0]} terminals, expected {terminals}")
    # The design flows the cube sets state (flows_scaled_L_per_min), which a reader that knew
    # only flow_value_* dropped without a word.
    shape = _shape(store, "points/trees.terminals/flow_scaled")
    if shape != [terminals]:
        raise SystemExit(f"{store}: {shape[0]} terminal flows, expected {terminals}")
    # The tree of every terminal, as codes into the names (geometry/1 since the labels left the
    # attributes, which the root's listing repeats).
    shape = _shape(store, "points/trees.terminals/label")
    if shape != [terminals]:
        raise SystemExit(f"{store}: {shape[0]} terminal labels, expected {terminals}")
    print(
        f"{store.parent.name}: 4 trees of {edges} edges, {terminals} terminals, commit ok"
    )


if __name__ == "__main__":
    main()

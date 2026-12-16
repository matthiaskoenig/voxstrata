# /// script
# requires-python = ">=3.12"
# dependencies = ["numpy>=2", "zarr>=3.1,<4"]
# ///
"""Append lenvatinib flux images to a derived HCC report, once per report.

uv run scripts/examples/hcc_tree_fluxes.py REPORT_DIR
"""

import argparse
import json
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np
import zarr
from hcc_tree_report import block_sum, sha256

UNITS = "mM um/s"
METHOD = (
    "At the saved end-frame state, H is the harmonic mean of the neighbouring tissue "
    "fractions. Q = (k_across / viscosity) h H (p_low - p_high). Each signed face "
    "rate is Q C_upwind + D porosity h H (C_low - C_high). Box and pure lumen faces "
    "are closed. Sum the two rates along the axis and divide by 2 h². Coarse levels "
    "average signed components over tissue voxels. Reconstructed from float32 images."
)


def component(theta, pressure, concentration, dimension, *, h, k, mu, diffusion, phi):
    """Interior faces follow CpuLane::avascular_flux and PerfusionProblem::face_g.

    Here the vessel-tree box has no exterior bath. Both adjacent centres see the
    same signed face rate, even where flow reverses.
    """
    lo = [slice(None)] * 3
    hi = lo.copy()
    lo[dimension] = slice(None, -1)
    hi[dimension] = slice(1, None)
    lo, hi = tuple(lo), tuple(hi)
    a, b = theta[lo], theta[hi]
    active = (a > 0) & (b > 0)
    weight = np.divide(
        2 * a * b, a + b, out=np.zeros_like(a, dtype=float), where=active
    )
    flow = (k / mu) * h * weight * (pressure[lo] - pressure[hi])
    low, high = concentration[lo], concentration[hi]
    rate = flow * np.where(flow >= 0, low, high) + diffusion * phi * h * weight * (
        low - high
    )
    rate[~active] = 0
    total = np.zeros_like(theta, dtype=float)
    total[lo] += rate
    total[hi] += rate
    total[theta == 0] = np.nan
    return total / (2 * h**2)


def mean_component(values, width):
    if width == 1:
        return values
    tissue = np.isfinite(values)
    count = block_sum(tissue.astype(int), width)
    total = block_sum(np.where(tissue, values, 0), width)
    return np.divide(total, count, out=np.full_like(total, np.nan), where=count > 0)


def info(axis, params):
    source = {"citation": "Resolved native study and result grid", "doi": None}
    return {
        "long_name": f"Lenvatinib flux density along +{axis}",
        "units": UNITS,
        "kind": "observation",
        "description": (
            f"End-frame advective and diffusive flux along +{axis} in tissue blood. "
            "Excludes vessel lumen transport and well exchange. Not an interval balance."
        ),
        "derivation": {
            "method": METHOD,
            "level": None,
            "inputs": [
                {"name": name, "compartment": None, "role": role}
                for name, role in (
                    ("pressure", "tissue pressure in Pa"),
                    ("tissue_fraction", "open face weighting"),
                    ("lenvatinib", "tissue blood concentration in mM"),
                )
            ],
            "parameters": [
                {"name": name, "value": params[key], "units": units, "source": source}
                for key, name, units in (
                    ("h", "voxel edge", "um"),
                    ("k", "k_across", "um²"),
                    ("mu", "viscosity", "Pa s"),
                    ("diffusion", "D", "um²/s"),
                    ("phi", "porosity", ""),
                )
            ],
        },
    }


def create_levels(stage, template, name, axis, params):
    ome = deepcopy(template.attrs["ome"])
    scale = ome["multiscales"][0]
    scale["name"] = name
    group = stage.create_group(
        name, attributes={"ome": ome, "voxstrata": info(axis, params)}
    )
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


def append_fluxes(report):
    store = report / "result.zarr"
    manifest = store / "hcc-report.json"
    hashes = json.loads(manifest.read_text())["input_sha256"]
    sources = (
        "inputs/study.resolved.json",
        "properties/pressure/",
        "properties/tissue_fraction/",
        "fields/lenvatinib/",
    )
    for path, digest in hashes.items():
        if path.startswith(sources) and sha256(store / path) != digest:
            raise ValueError(f"Native input changed: {path}")
    names = [f"flux.lenvatinib.{axis}" for axis in "xyz"]
    provenance = store / "hcc-fluxes.json"
    root = zarr.open_group(store, mode="r+")
    meta = root.attrs["voxstrata"]
    if provenance.exists() or any(
        name in meta["fields"] or (store / "fields" / name).exists() for name in names
    ):
        raise FileExistsError("Refusing to overwrite existing fluxes")
    study = json.loads((store / "inputs/study.resolved.json").read_text())
    perfusion = study["perfusion"]
    field = next(f for f in study["fields"] if f["id"] == "lenvatinib")
    if (
        not field["advection"]
        or "terminal_conductance_total_um3_per_s_pa" not in perfusion
    ):
        raise ValueError("Expected the perfused vessel-tree HCC study")
    params = {
        "h": meta["grid"]["voxel_um"],
        "k": perfusion["k_across"],
        "mu": perfusion["viscosity"],
        "diffusion": field["diffusion"],
        "phi": field["porosity"],
    }
    template = root["fields/lenvatinib"]
    theta = root["properties/tissue_fraction/0"][:].astype(float)
    pressure = root["properties/pressure/0"][:].astype(float)
    wet = theta > 0
    if not np.isfinite(pressure[wet]).all():
        raise ValueError("Missing pressure in tissue")
    drug = template["0"]
    # Build complete image groups before exposing the new names to the viewer.
    with TemporaryDirectory(dir=report) as tmp:
        stage = zarr.open_group(tmp, mode="w")
        levels = {
            name: list(create_levels(stage, template, name, axis, params))
            for name, axis in zip(names, "xyz", strict=True)
        }
        ranges = {a.path: [] for arrays in levels.values() for a in arrays}
        for i in range(len(meta["times"])):
            concentration = drug[i].astype(float)
            if not np.isfinite(concentration[wet]).all():
                raise ValueError(f"Missing concentration in tissue at frame {i}")
            for axis, name in enumerate(names):
                values = component(theta, pressure, concentration, 2 - axis, **params)
                for level, array in enumerate(levels[name]):
                    data = mean_component(values, 2**level).astype("f4")
                    if np.isinf(data).any() or (
                        level == 0 and not np.isfinite(data[wet]).all()
                    ):
                        raise ValueError(f"Invalid {name} at frame {i}, level {level}")
                    array[i] = data
                    ranges[array.path].append(
                        [float(np.nanmin(data)), float(np.nanmax(data))]
                    )
        for arrays in levels.values():
            for array in arrays:
                array.attrs.update({"range": ranges[array.path], "units": UNITS})
        for name in names:
            (Path(tmp) / name).rename(store / "fields" / name)
    record = {
        "script_sha256": sha256(Path(__file__)),
        "input_manifest_sha256": sha256(manifest),
        "inputs": list(sources),
        "fields": names,
        "units": UNITS,
        "method": METHOD,
        "parameters": params,
        "scope": "Instantaneous tissue blood only. Excludes well exchange, vessel lumen transport and interval balances.",
    }
    provenance.write_text(json.dumps(record, indent=2) + "\n")
    meta["fields"].extend(names)
    root.attrs["voxstrata"] = meta


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    append_fluxes(parser.parse_args().report)

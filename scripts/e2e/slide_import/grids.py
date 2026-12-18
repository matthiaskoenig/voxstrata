"""The prediction maps of one slide which are not on a level of its H&E slide, one name per line.

slideviz's mesh_inputs.py places the lumen mask and the CYP2E1 readout by their shape on a level of the H&E slide,
and write_scene.py wants the readout on the working grid of the lobules file; a map written before the slide was
cropped anew is on the old pyramid and fits neither. Prints `lumen`, `lobules` or `readout` for each such map and
`missing <file>` for a map that is not there. Runs in the uv environment of slideviz:

    uv run --project ~/git/slideviz python grids.py --slides SLIDEVIZ_DATA --predictions DIR --slide mouse_apap_281mg_m1
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

import numpy as np

# The maps: name, file suffix after the slide stem, the array whose shape is the map's grid.
MAPS = (
    ("lumen", "_he_lumen.npz", "lumen"),
    ("lobules", "_cyp2e1_lobules.npz", "position"),
    ("readout", "_cyp2e1_readout.npz", "position"),
)


def main() -> None:
    """Print the stale and the missing maps of the slide."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--slides", type=Path, required=True, help="the folder of the slides (read only)")
    parser.add_argument("--predictions", type=Path, required=True, help="the folder of the maps")
    parser.add_argument("--slide", required=True, help="the slide stem without the stain")
    args = parser.parse_args()

    # no bytecode of slideviz's modules in its checkout; set before the first of them is imported
    sys.dont_write_bytecode = True
    from slideviz.io.reader import find_slide, open_slide

    _, levels = open_slide(find_slide(args.slides, f"{args.slide}_he"))
    shapes = {tuple(level.shape[:2]) for level in levels}
    for name, suffix, key in MAPS:
        path = args.predictions / f"{args.slide}{suffix}"
        if not path.exists():
            print(f"missing {path.name}")
            continue
        with np.load(path) as stored:
            if tuple(stored[key].shape) not in shapes:
                print(name)


if __name__ == "__main__":
    main()

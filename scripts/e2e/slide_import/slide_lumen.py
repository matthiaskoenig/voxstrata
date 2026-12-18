"""The lumen mask of one H&E slide by slideviz's `necrosis_lumen.slide_lumen`, as necrosis_lumen.py writes it.

necrosis_lumen.py makes the mask with `slide_lumen` from the H&E slide alone and adds, from the nested per-tile
necrosis predictions, the lumen share of each tile and a check of the tiles' areas. Those predictions are not
available here, so this calls `slide_lumen` on the slide as necrosis_lumen.py does and writes the keys of its file
that the mask needs: `lumen` (bool, on the H&E level nearest LUMEN_UM), `lumen_um` and `meta` (with the same
`slide`, `animal`, `rule` and `settings`), without `tile_lumen` and the areas. mesh_inputs.py reads `lumen` and
`meta["slide"]` only. Runs in the uv environment of slideviz, which it imports necrosis_lumen.py from:

    uv run --project ~/git/slideviz python slide_lumen.py --repo ~/git/slideviz --slides SLIDEVIZ_DATA \
        --slide mouse_apap_281mg_m1 --out OUT/predictions/mouse_apap_281mg_m1_he_lumen.npz
"""

from __future__ import annotations

import argparse
import importlib
import json
import sys
from datetime import UTC, datetime
from pathlib import Path

import numpy as np

PREFIX = "mouse_apap_"


def main() -> None:
    """Write the lumen file of the slide."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", type=Path, required=True, help="the slideviz checkout (its scripts/)")
    parser.add_argument("--slides", type=Path, required=True, help="the folder of the slides (read only)")
    parser.add_argument("--slide", required=True, help="the slide stem without the stain")
    parser.add_argument("--out", type=Path, required=True, help="the npz file to write")
    args = parser.parse_args()

    # no bytecode of slideviz's modules in its checkout; set before the first of them is imported
    sys.dont_write_bytecode = True
    from slideviz.data.provenance import code_version
    from slideviz.io.reader import find_slide

    scripts = args.repo.resolve() / "scripts"
    sys.path.insert(0, str(scripts))
    necrosis_lumen = importlib.import_module("necrosis_lumen")
    stem = f"{args.slide}_he"
    path = find_slide(args.slides, stem)
    lumen, lumen_um, _ = necrosis_lumen.slide_lumen(path)
    meta = {
        "slide": stem,
        "animal": args.slide.removeprefix(PREFIX),
        "rule": "tissue.lumen_mask on dab.glass_like inside the tissue outline",
        "settings": {
            "LUMEN_UM": necrosis_lumen.LUMEN_UM,
            "GLASS_OD": necrosis_lumen.dab.GLASS_OD,
            "LUMEN_OPEN_UM": necrosis_lumen.tissue.LUMEN_OPEN_UM,
            "LUMEN_MIN_UM2": necrosis_lumen.tissue.LUMEN_MIN_UM2,
        },
        "code": code_version(scripts / "necrosis_lumen.py"),
        "writer": "voxstrata scripts/e2e/slide_import/slide_lumen.py: necrosis_lumen.slide_lumen without the "
        "per-tile predictions (no tile_lumen, no areas)",
        "slide_file": path.name,
        "written": datetime.now(UTC).isoformat(timespec="seconds"),
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    np.savez_compressed(args.out, lumen=lumen, lumen_um=lumen_um, meta=json.dumps(meta))
    print(f"{args.out.name}: {lumen.shape[0]} x {lumen.shape[1]} at {lumen_um:.4f} um, {int(lumen.sum())} lumen px")


if __name__ == "__main__":
    main()

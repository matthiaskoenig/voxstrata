#!/usr/bin/env python3
"""The voxel example's study: the bile study of the voxel engine at 1000 um, its first 600 s.

Usage: python3 scripts/examples/voxel_example_study.py <out dir>

Writes <out dir>/voxel.scene.json and <out dir>/voxel.study.json from
testdata/studies/voxels/vessels_10_ged_trees.scene.json and vessels_10_ged_trees_bile.study.json:
the scene at `voxel_um` 1000 (200,000 voxels; two levels), the study over its first 600 s with an
output every 10 s, the images' times cut there, the MRI and the images at most at level 1 (the
coarser of the two), and the paths of the mesh and the cell model absolute, so that the files may
lie anywhere. Then `voxstrata run <out dir>/voxel.study.json --device cpu --threads 2` makes about
30 MB of store in about 50 s on a CI runner. .github/workflows/showcase.yml (the job showcase of
ci.yml) runs it; the voxel example of Studio's site (matthiaskoenig/voxstrata-studio) is its store.
"""

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "testdata" / "studies" / "voxels"
VOXEL_UM = 1000.0
END_S = 600.0
EVERY_S = 10
# The grid of 1000 um has two levels, 0 and 1.
MAX_LEVEL = 1


def write(out: Path) -> tuple[Path, Path]:
    """Writes the scene and the study into out; returns their paths."""
    out.mkdir(parents=True, exist_ok=True)
    scene = json.loads((SOURCE / "vessels_10_ged_trees.scene.json").read_text())
    scene["mesh"]["voxel_um"] = VOXEL_UM
    scene["mesh"]["path"] = str((SOURCE / scene["mesh"]["path"]).resolve())
    scene_path = out / "voxel.scene.json"
    scene_path.write_text(json.dumps(scene))

    study = json.loads((SOURCE / "vessels_10_ged_trees_bile.study.json").read_text())
    study["scene"] = scene_path.name
    study["time"]["end"] = END_S
    study["time"]["outputs"] = [float(t) for t in range(0, int(END_S) + 1, EVERY_S)]
    for image in study["voxel"]["images"]:
        if "times" in image:
            image["times"] = [t for t in image["times"] if t <= END_S]
        if "level" in image:
            image["level"] = min(image["level"], MAX_LEVEL)
    study["voxel"]["mri"]["level"] = MAX_LEVEL
    study["cells"]["model"] = str((SOURCE / study["cells"]["model"]).resolve())
    study_path = out / "voxel.study.json"
    study_path.write_text(json.dumps(study))
    return scene_path, study_path


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__.strip().splitlines()[2], file=sys.stderr)
        return 2
    for path in write(Path(sys.argv[1])):
        print(path)
    return 0


if __name__ == "__main__":
    sys.exit(main())

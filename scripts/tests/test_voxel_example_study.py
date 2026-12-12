"""Tests of scripts/examples/voxel_example_study.py, the voxel viewer's example study.

Run: uvx pytest -q scripts/tests/test_voxel_example_study.py
"""

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "examples" / "voxel_example_study.py"
SOURCE = ROOT / "testdata" / "studies" / "voxels"


def run(*args, cwd):
    return subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        cwd=cwd,
        check=False,
        capture_output=True,
        text=True,
    )


def test_usage_errors_exit_2(tmp_path):
    for args in [(), ("a", "b")]:
        result = run(*args, cwd=tmp_path)
        assert result.returncode == 2
        assert "Usage" in result.stderr


def test_the_study_is_the_bile_study_at_1000_um_over_600_s(tmp_path):
    out = tmp_path / "study"
    # From another directory: every path it writes is absolute or beside the study.
    result = run(str(out), cwd=tmp_path)
    assert result.returncode == 0, result.stderr
    assert result.stdout.split() == [
        str(out / "voxel.scene.json"),
        str(out / "voxel.study.json"),
    ]
    scene = json.loads((out / "voxel.scene.json").read_text())
    source_scene = json.loads((SOURCE / "vessels_10_ged_trees.scene.json").read_text())
    assert scene["mesh"]["voxel_um"] == 1000.0
    assert Path(scene["mesh"]["path"]).is_absolute()
    assert Path(scene["mesh"]["path"]).exists()
    # Nothing else of the scene changed.
    for key in ("voxel_um", "path"):
        scene["mesh"].pop(key)
        source_scene["mesh"].pop(key)
    assert scene == source_scene

    study = json.loads((out / "voxel.study.json").read_text())
    assert study["scene"] == "voxel.scene.json"
    assert study["time"]["end"] == 600.0
    assert study["time"]["outputs"] == [float(t) for t in range(0, 601, 10)]
    assert Path(study["cells"]["model"]).is_absolute()
    assert Path(study["cells"]["model"]).is_file()
    assert study["voxel"]["mri"]["level"] == 1
    images = study["voxel"]["images"]
    assert images
    for image in images:
        assert all(t <= 600 for t in image.get("times", [])), image
        assert image.get("level", 0) <= 1, image

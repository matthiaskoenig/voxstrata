"""Tests of scripts/licenses/attribution.py, the one source of the models' attribution.

Run: uvx pytest -q scripts/tests/test_attribution.py

The license files which carry the attribution of the CC BY-SA 4.0 models are made from templates
when they are packed; these tests hold the templates to the source (scripts/licenses/models.txt).
The packed copies themselves are compared with it by the tests of the packing:
test_showcase.py (the showcase's LICENSE-DATA), test_pack_contract.py (that of
@voxstrata/contract) and test_notices.py (the preamble of the notice of @voxstrata/wasm).
"""

import importlib.util
import re
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "licenses" / "attribution.py"
MODELS = ROOT / "scripts" / "licenses" / "models.txt"
# Each template with the models whose attribution it holds.
TEMPLATES = {
    "crates/contracts/npm/LICENSE-DATA.in": [
        "spt_liver_cell.xml",
        "gdeobdtpa_liver_bile.xml",
    ],
    "scripts/release/showcase-LICENSE-DATA.in": [
        "spt_liver_cell.xml",
        "gdeobdtpa_liver_bile.xml",
    ],
    "scripts/licenses/preamble.txt": ["spt_liver_cell.xml"],
}


def attribution():
    spec = importlib.util.spec_from_file_location("attribution", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_the_source_holds_a_block_per_model_of_testdata():
    blocks = attribution().blocks()
    assert sorted(blocks) == ["gdeobdtpa_liver_bile.xml", "spt_liver_cell.xml"]
    for name, block in blocks.items():
        assert (ROOT / "testdata" / "models" / name).is_file(), name
        assert "Copyright (c) 2026 Matthias König." in block, name
        assert "https://github.com/matthiaskoenig/pkdb_models" in block, name


@pytest.mark.parametrize("rel", sorted(TEMPLATES))
def test_each_template_takes_its_models_from_the_source(rel):
    module = attribution()
    template = (ROOT / rel).read_text()
    # No copy by hand: the attribution is in the source alone.
    assert "Copyright (c)" not in template
    assert re.findall(r"^@MODELS ([^@\n]+)@$", template, re.MULTILINE) == [
        " ".join(TEMPLATES[rel])
    ]
    text = module.render(template)
    blocks = module.blocks()
    assert "\n\n".join(blocks[name] for name in TEMPLATES[rel]) in text
    assert "@MODELS" not in text


def test_the_script_writes_the_rendering_and_refuses_an_unknown_model(tmp_path):
    template = tmp_path / "LICENSE-DATA.in"
    template.write_text("Data.\n\n@MODELS spt_liver_cell.xml@\n\nEnd.\n")
    out = tmp_path / "LICENSE-DATA"
    run = [sys.executable, str(SCRIPT), str(template), str(out)]
    result = subprocess.run(run, check=False, capture_output=True, text=True)
    assert result.returncode == 0, result.stderr
    block = attribution().blocks()["spt_liver_cell.xml"]
    assert out.read_text() == f"Data.\n\n{block}\n\nEnd.\n"
    template.write_text("@MODELS spt_liver_cell.xml other.xml@\n")
    out.unlink()
    result = subprocess.run(run, check=False, capture_output=True, text=True)
    assert result.returncode == 1
    assert "other.xml: no attribution in" in result.stderr
    assert not out.exists()
    result = subprocess.run(
        [sys.executable, str(SCRIPT), str(template)],
        check=False,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 2
    assert "usage" in result.stderr

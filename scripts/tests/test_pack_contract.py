"""Tests of scripts/contract/pack-contract.sh, the packing of @voxstrata/contract.

Run: uvx pytest -q scripts/tests/test_pack_contract.py

They need Node and npm (else they skip), and npm's registry or its cache for `npm ci`. The tests
of a whole package need the golden stores of scripts/contract/golden.sh in VOXSTRATA_GOLDEN_DIR
(else they skip).
"""

import importlib.util
import json
import os
import shutil
import subprocess
import tarfile
import tomllib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
PACK = ROOT / "scripts" / "contract" / "pack-contract.sh"
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"][
    "version"
]
MAX_BYTES = 20_000_000
# package.json's repository: the object form npm's publish keeps as it is (it rewrites the
# shorthand "github:owner/repo", with a warning), which provenance compares with the workflow's
# repository, its directory the package's source.
REPOSITORY = {
    "type": "git",
    "url": "git+https://github.com/matthiaskoenig/voxstrata.git",
    "directory": "crates/contracts/npm",
}

needs_node = pytest.mark.skipif(
    shutil.which("node") is None or shutil.which("npm") is None, reason="no Node or npm"
)
GOLDEN = os.environ.get("VOXSTRATA_GOLDEN_DIR")
needs_golden = pytest.mark.skipif(
    not GOLDEN, reason="no golden stores (VOXSTRATA_GOLDEN_DIR)"
)


def attribution():
    """scripts/licenses/attribution.py as a module: the attribution of the license files."""
    path = ROOT / "scripts" / "licenses" / "attribution.py"
    spec = importlib.util.spec_from_file_location("attribution", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def pack(golden: Path, out: Path) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["bash", str(PACK), str(golden), str(out)],
        check=False,
        capture_output=True,
        text=True,
        timeout=600,
    )


def golden_copy(tmp_path: Path) -> Path:
    copy = tmp_path / "golden"
    shutil.copytree(GOLDEN, copy)
    return copy


def test_usage_errors_exit_2(tmp_path):
    result = subprocess.run(
        ["bash", str(PACK)], check=False, capture_output=True, text=True
    )
    assert result.returncode == 2
    assert "usage" in result.stderr
    result = pack(tmp_path, tmp_path / "out")
    assert result.returncode == 2
    assert "no manifest.json" in result.stderr


def test_the_repository_is_in_its_object_form():
    package = json.loads((ROOT / "crates/contracts/npm/package.json").read_text())
    assert package["repository"] == REPOSITORY


@needs_node
def test_a_format_outside_formats_and_another_version_are_named(tmp_path):
    golden = tmp_path / "golden"
    golden.mkdir()
    manifest = {"voxstrata": "0.0.9", "formats": ["result/4", "result/9"], "cases": []}
    (golden / "manifest.json").write_text(json.dumps(manifest))
    out = tmp_path / "out"
    result = pack(golden, out)
    assert result.returncode == 1, result.stdout + result.stderr
    assert "the format result/9 is not in FORMATS" in result.stderr
    assert "the format result/4" not in result.stderr
    assert f"voxstrata 0.0.9, the package {VERSION}" in result.stderr
    assert not out.exists() or not any(out.iterdir())


@needs_node
@needs_golden
def test_the_golden_stores_pack_within_the_budget(tmp_path):
    out = tmp_path / "out"
    result = pack(Path(GOLDEN), out)
    assert result.returncode == 0, result.stdout + result.stderr
    tarball = Path(result.stdout.splitlines()[-1])
    assert tarball == out / f"voxstrata-contract-{VERSION}.tgz"
    assert tarball.stat().st_size <= MAX_BYTES
    with tarfile.open(tarball) as tar:
        names = {m.name for m in tar.getmembers() if m.isfile()}
        package = json.load(tar.extractfile("package/package.json"))
        notice = tar.extractfile("package/LICENSE-DATA").read().decode()
    # golden/ is CC BY-SA 4.0 (its models'), the rest MIT; the notice names both models.
    assert package["license"] == "MIT AND CC-BY-SA-4.0"
    assert package["repository"] == REPOSITORY
    for words in ["CC BY-SA 4.0", "spt_liver_cell.xml", "gdeobdtpa_liver_bile.xml"]:
        assert words in notice, words
    # The template with the models' attribution of scripts/licenses/models.txt.
    template = ROOT / "crates" / "contracts" / "npm" / "LICENSE-DATA.in"
    assert notice == attribution().render(template.read_text())
    manifest = json.loads((Path(GOLDEN) / "manifest.json").read_text())
    expected = {"package/package.json", "package/README.md", "package/LICENSE"}
    expected |= {"package/dist/index.js", "package/dist/index.d.ts"}
    expected |= {"package/golden/manifest.json", "package/LICENSE-DATA"}
    for schema in (ROOT / "schemas").glob("*.schema.json"):
        expected.add(f"package/schemas/{schema.name}")
        expected.add(
            f"package/dist/types/{schema.name.removesuffix('.schema.json')}.d.ts"
        )
    for case in manifest["cases"]:
        expected |= {f"package/golden/{case['name']}/{f}" for f in case["files"]}
    assert names == expected


@needs_node
@needs_golden
def test_a_store_unlike_its_type_fails_the_type_test(tmp_path):
    golden = golden_copy(tmp_path)
    root = golden / "voxel-vessels" / "result.zarr" / "zarr.json"
    data = json.loads(root.read_text())
    data["attributes"]["voxstrata"]["no_such_key"] = 1
    root.write_text(json.dumps(data))
    out = tmp_path / "out"
    result = pack(golden, out)
    assert result.returncode == 1
    assert "no_such_key" in result.stdout + result.stderr
    assert not out.exists() or not any(out.iterdir())


@needs_node
@needs_golden
def test_a_package_over_20_mb_is_refused_and_removed(tmp_path):
    golden = golden_copy(tmp_path)
    (golden / "voxel-vessels" / "noise.bin").write_bytes(
        os.urandom(MAX_BYTES + 1_000_000)
    )
    out = tmp_path / "out"
    result = pack(golden, out)
    assert result.returncode == 1
    assert f"over {MAX_BYTES} (20 MB); removed" in result.stderr
    assert not any(out.iterdir())

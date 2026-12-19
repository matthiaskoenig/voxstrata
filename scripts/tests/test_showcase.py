"""Tests of scripts/release/showcase.sh, the showcase archive of a release.

Run: uvx pytest -q scripts/tests/test_showcase.py

The script packs stand-ins for the stores of the three runs (a result.zarr with its root
attributes and a chunk), as .github/workflows/showcase.yml runs it on the real ones.
"""

import hashlib
import importlib.util
import io
import json
import os
import subprocess
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SHOWCASE = ROOT / "scripts" / "release" / "showcase.sh"
VERSION = "0.1.1"
COMMIT = "0123456789abcdef0123456789abcdef01234567"
NAMES = ["lobule-2d", "lobule-3d", "voxel-bile-1000um"]
# The root attributes of each stand-in store: result/4 stores name their version, the voxel
# engine's its contract under voxstrata.
ATTRIBUTES = {
    "lobule-2d": {"version": "result/4"},
    "lobule-3d": {"version": "result/4"},
    "voxel-bile-1000um": {"voxstrata": {"contract": "voxel/1"}},
}


def attribution():
    """scripts/licenses/attribution.py as a module: the attribution of the license files."""
    path = ROOT / "scripts" / "licenses" / "attribution.py"
    spec = importlib.util.spec_from_file_location("attribution", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def run(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["bash", str(SHOWCASE), *args],
        check=False,
        capture_output=True,
        text=True,
        timeout=120,
    )


def runs(tmp_path: Path) -> Path:
    runs = tmp_path / "runs"
    for name in NAMES:
        store = runs / name / "result.zarr"
        (store / "c").mkdir(parents=True)
        (store / "zarr.json").write_text(
            json.dumps({"zarr_format": 3, "attributes": ATTRIBUTES[name]})
        )
        (store / "c" / "0").write_bytes(name.encode())
    return runs


def members(archive: Path) -> dict[str, bytes]:
    with tarfile.open(archive) as tar:
        return {
            m.name: tar.extractfile(m).read() for m in tar.getmembers() if m.isfile()
        }


def test_the_script_is_executable():
    # The release workflow runs it as a program.
    assert os.access(SHOWCASE, os.X_OK)


def test_usage_errors_exit_2(tmp_path):
    good = runs(tmp_path)
    for args in [
        (),
        (VERSION, COMMIT, str(good)),
        ("v0.1.1", COMMIT, str(good), str(tmp_path / "out")),
        (VERSION, "abc", str(good), str(tmp_path / "out")),
    ]:
        result = run(*args)
        assert result.returncode == 2, args
        assert "usage" in result.stderr
    result = run(VERSION, COMMIT, str(tmp_path / "none"), str(tmp_path / "out"))
    assert result.returncode == 2
    assert "lobule-2d/result.zarr: missing" in result.stderr


def test_the_archive_holds_the_stores_the_manifest_and_the_licenses(tmp_path):
    out = tmp_path / "out"
    result = run(VERSION, COMMIT, str(runs(tmp_path)), str(out))
    assert result.returncode == 0, result.stdout + result.stderr
    archive = Path(result.stdout.splitlines()[-1])
    assert archive == out / f"voxstrata-showcase-{VERSION}.tar"
    with tarfile.open(archive) as tar:
        infos = tar.getmembers()
    assert [m.name for m in infos] == sorted(
        [
            "manifest.json",
            "LICENSE",
            "LICENSE-DATA",
            *(f"{n}.result.zarr.tar" for n in NAMES),
        ]
    )
    assert all(m.mtime == 0 and m.uid == 0 and m.gid == 0 for m in infos)
    assert all(m.mode == 0o644 for m in infos)
    files = members(archive)
    assert files["LICENSE"] == (ROOT / "LICENSE").read_bytes()
    # The template with the models' attribution of scripts/licenses/models.txt.
    template = ROOT / "scripts" / "release" / "showcase-LICENSE-DATA.in"
    assert files["LICENSE-DATA"].decode() == attribution().render(template.read_text())
    data = files["LICENSE-DATA"].decode()
    for words in ["CC BY-SA 4.0", "spt_liver_cell.xml", "gdeobdtpa_liver_bile.xml"]:
        assert words in data, words
    manifest = json.loads(files["manifest.json"])
    assert manifest["voxstrata"] == VERSION
    assert manifest["commit"] == COMMIT
    assert manifest["licenses"] == {
        "stores": {"license": "CC-BY-SA-4.0", "file": "LICENSE-DATA"},
        "manifest.json": {"license": "MIT", "file": "LICENSE"},
    }
    assert [store["name"] for store in manifest["stores"]] == NAMES
    for store in manifest["stores"]:
        body = files[store["file"]]
        assert store["sha256"] == hashlib.sha256(body).hexdigest()
        assert store["bytes"] == len(body)
        with tarfile.open(fileobj=io.BytesIO(body)) as tar:
            inner = {m.name: m for m in tar.getmembers()}
        assert "result.zarr/zarr.json" in inner and "result.zarr/c/0" in inner
        assert all(m.mtime == 0 and m.uid == 0 for m in inner.values())
        # The modes normalized, whatever the umask of the run.
        assert all(
            m.mode & 0o022 == 0 and m.mode & 0o444 == 0o444 for m in inner.values()
        )
    formats = {store["name"]: store["format"] for store in manifest["stores"]}
    assert formats == {
        "lobule-2d": "result/4",
        "lobule-3d": "result/4",
        "voxel-bile-1000um": "voxel/1",
    }
    assert "changed" in manifest["stores"][2]


def test_two_runs_give_the_same_bytes(tmp_path):
    stores = runs(tmp_path)
    archives = []
    for out, umask in ((tmp_path / "a", 0o022), (tmp_path / "b", 0o002)):
        # The second store's files group-writable, as another umask leaves them.
        for path in stores.rglob("*"):
            path.chmod((0o777 if path.is_dir() else 0o666) & ~umask)
        result = run(VERSION, COMMIT, str(stores), str(out))
        assert result.returncode == 0, result.stdout + result.stderr
        archives.append(Path(result.stdout.splitlines()[-1]).read_bytes())
    assert archives[0] == archives[1]

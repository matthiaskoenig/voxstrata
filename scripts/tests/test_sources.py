"""Tests of scripts/release/sources.sh, the sources asset of a release (Mmg's LGPL part).

Run: uvx pytest -q scripts/tests/test_sources.py

They run the script in a copy of the files it reads, with a stand-in for Mmg's tarball whose
sha256 the copy's deps/versions.env pins: no network.
"""

import gzip
import hashlib
import io
import os
import re
import shutil
import subprocess
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SOURCES = Path("scripts") / "release" / "sources.sh"
VERSION = "0.1.1"
NAME = f"voxstrata-sources-{VERSION}"
VERSIONS = (ROOT / "deps" / "versions.env").read_text()
MMG_VERSION = re.search(r"^MMG_VERSION=(\S+)$", VERSIONS, re.MULTILINE).group(1)
PATCHES = sorted(
    p.name for p in (ROOT / "scripts" / "deps" / "patches").glob("*.patch")
)
# What the script copies, as it is, to the same path in the archive.
COPIED = [
    "scripts/deps/build-wasi.sh",
    "scripts/deps/fetch.sh",
    "scripts/deps/lib.sh",
    "scripts/deps/patches/README.md",
    *(f"scripts/deps/patches/{name}" for name in PATCHES),
    "scripts/wasm/build.sh",
    "rust-toolchain.toml",
]
TEXTS = ["GPL-3.0.txt", "LGPL-3.0.txt"]


def run(
    root: Path, *args: str, env: dict[str, str] | None = None
) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["bash", str(root / SOURCES), *args],
        check=False,
        capture_output=True,
        text=True,
        timeout=300,
        env={**os.environ, **(env or {})},
    )


def stand_in_mmg() -> bytes:
    """A gzipped tarball of a stand-in for Mmg's source, the same bytes every time."""
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w", format=tarfile.GNU_FORMAT) as tar:
        for name, text in [
            ("CMakeLists.txt", "project(mmg)\n"),
            ("src/mmg2d/mmg2d.c", "int x;\n"),
        ]:
            info = tarfile.TarInfo(f"mmg-{MMG_VERSION}/{name}")
            body = text.encode()
            info.size = len(body)
            tar.addfile(info, io.BytesIO(body))
    return gzip.compress(data.getvalue(), mtime=0)


def tree(tmp_path: Path) -> Path:
    """A copy of what sources.sh reads, Mmg's tarball a stand-in pinned in its versions.env."""
    root = tmp_path / "repo"
    for rel in [str(SOURCES), *COPIED, *(f"scripts/licenses/texts/{t}" for t in TEXTS)]:
        (root / rel).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / rel, root / rel)
    mmg = stand_in_mmg()
    (root / "deps" / "src").mkdir(parents=True)
    (root / "deps" / "src" / f"mmg-v{MMG_VERSION}.tar.gz").write_bytes(mmg)
    pinned = re.sub(
        r"^MMG_SHA256=\S+$",
        f"MMG_SHA256={hashlib.sha256(mmg).hexdigest()}",
        VERSIONS,
        flags=re.MULTILINE,
    )
    (root / "deps" / "versions.env").write_text(pinned)
    return root


def test_the_script_is_executable():
    # The release workflow runs it as a program.
    assert os.access(ROOT / SOURCES, os.X_OK)


def test_usage_errors_exit_2(tmp_path):
    for args in [
        (),
        (VERSION,),
        (VERSION, "a", "b"),
        ("1.2", str(tmp_path)),
        ("v0.1.1", "x"),
    ]:
        result = run(ROOT, *args)
        assert result.returncode == 2, args
        assert "usage" in result.stderr


def test_two_runs_give_the_same_bytes(tmp_path):
    root = tree(tmp_path)
    archives = []
    for out in (tmp_path / "a", tmp_path / "b"):
        result = run(root, VERSION, str(out))
        assert result.returncode == 0, result.stdout + result.stderr
        archive = Path(result.stdout.splitlines()[-1])
        assert archive == out / f"{NAME}.tar"
        archives.append(archive.read_bytes())
    assert archives[0] == archives[1]
    assert not list((tmp_path / "a").glob("*.part"))


def test_the_archive_holds_mmg_the_patches_the_readme_and_the_texts(tmp_path):
    root = tree(tmp_path)
    result = run(root, VERSION, str(tmp_path / "out"))
    assert result.returncode == 0, result.stdout + result.stderr
    with tarfile.open(Path(result.stdout.splitlines()[-1])) as tar:
        members = tar.getmembers()
        names = [m.name for m in members]
        files = {
            m.name.removeprefix(f"{NAME}/"): tar.extractfile(m).read()
            for m in members
            if m.isfile()
        }
    # Sorted, with fixed times, owners and modes.
    assert names == sorted(names)
    assert all(m.mtime == 0 and m.uid == 0 and m.gid == 0 for m in members)
    assert all(m.uname in ("", "root") and m.gname in ("", "root") for m in members)
    assert all(m.mode & 0o022 == 0 for m in members)
    assert all(name == NAME or name.startswith(f"{NAME}/") for name in names)
    mmg = f"mmg/mmg-v{MMG_VERSION}.tar.gz"
    assert set(files) == {mmg, "README", "deps/versions.env", *COPIED, *TEXTS}
    assert (
        files[mmg]
        == (root / "deps" / "src" / f"mmg-v{MMG_VERSION}.tar.gz").read_bytes()
    )
    for rel in COPIED:
        assert files[rel] == (ROOT / rel).read_bytes(), rel
    for name in TEXTS:
        assert (
            files[name] == (ROOT / "scripts" / "licenses" / "texts" / name).read_bytes()
        )
    assert files["deps/versions.env"] == (root / "deps" / "versions.env").read_bytes()
    assert any(name.startswith("mmg-") for name in PATCHES)
    readme = files["README"].decode()
    for words in [
        f"@voxstrata/wasm {VERSION}",
        f"Mmg {MMG_VERSION}",
        f"git clone --branch v{VERSION}",
        "scripts/deps/build-wasi.sh",
        "scripts/wasm/build.sh --browser",
        *(f"  {name}\n" for name in PATCHES if name.startswith("mmg-")),
    ]:
        assert words in readme, words
    # The scripts stay runnable.
    modes = {m.name.removeprefix(f"{NAME}/"): m.mode for m in members}
    assert modes["scripts/deps/build-wasi.sh"] & 0o111


def test_a_tarball_other_than_the_pinned_one_is_refused(tmp_path):
    root = tree(tmp_path)
    (root / "deps" / "src" / f"mmg-v{MMG_VERSION}.tar.gz").write_bytes(b"not mmg")
    out = tmp_path / "out"
    result = run(root, VERSION, str(out))
    assert result.returncode == 1
    assert "not the sha256" in result.stderr
    assert not out.exists() or not any(out.iterdir())


# Stand-ins for the network tools of scripts/deps/fetch.sh: each logs its call to $STUB_LOG; curl
# writes the file of $STUB_MMG to its -o, git fails (no clone is wanted).
CURL = """#!/usr/bin/env bash
echo "curl $*" >>"$STUB_LOG"
while [[ $# -gt 0 ]]; do
  if [[ "$1" == -o ]]; then out="$2"; shift; fi
  shift
done
cp "$STUB_MMG" "$out"
"""
GIT = """#!/usr/bin/env bash
echo "git $*" >>"$STUB_LOG"
exit 1
"""


def test_without_the_tarball_it_fetches_mmg_alone(tmp_path):
    # The release job sources fetches Mmg's tarball, checked against its pin, and no other
    # source: no clone of PETSc or libCEED, no other tarball.
    root = tree(tmp_path)
    tarball = root / "deps" / "src" / f"mmg-v{MMG_VERSION}.tar.gz"
    mmg = tmp_path / "mmg.tar.gz"
    tarball.rename(mmg)
    bin = tmp_path / "bin"
    bin.mkdir()
    for name, body in [("curl", CURL), ("git", GIT)]:
        (bin / name).write_text(body)
        (bin / name).chmod(0o755)
    log = tmp_path / "calls.log"
    env = {
        "PATH": f"{bin}{os.pathsep}{os.environ['PATH']}",
        "STUB_LOG": str(log),
        "STUB_MMG": str(mmg),
    }
    result = run(root, VERSION, str(tmp_path / "out"), env=env)
    assert result.returncode == 0, result.stdout + result.stderr
    url = f"https://github.com/MmgTools/mmg/archive/v{MMG_VERSION}.tar.gz"
    assert log.read_text().splitlines() == [f"curl -fsSL -o {tarball}.part {url}"]
    assert tarball.read_bytes() == mmg.read_bytes()
    assert sorted(p.name for p in (root / "deps" / "src").iterdir()) == [tarball.name]
    # A fetched tarball of another sha256 is refused and removed.
    tarball.unlink()
    mmg.write_bytes(b"not mmg")
    result = run(root, VERSION, str(tmp_path / "other"), env=env)
    assert result.returncode == 1, result.stdout + result.stderr
    assert "does not have the sha256" in result.stderr
    assert not tarball.exists()
    # fetch.sh takes nothing but mmg.
    result = subprocess.run(
        ["bash", str(root / "scripts" / "deps" / "fetch.sh"), "petsc"],
        check=False, capture_output=True, text=True, timeout=60, env={**os.environ, **env},
    )  # fmt: skip
    assert result.returncode == 2
    assert "usage: scripts/deps/fetch.sh [mmg]" in result.stderr


def pin(name: str) -> str:
    return re.search(rf"^{name}=(\S+)$", VERSIONS, re.MULTILINE).group(1)


def readme(archive: Path) -> str:
    with tarfile.open(archive) as tar:
        return tar.extractfile(f"{NAME}/README").read().decode()


def test_the_readme_names_every_upstream_source_with_its_pins(tmp_path):
    root = tree(tmp_path)
    result = run(root, VERSION, str(tmp_path / "out"))
    assert result.returncode == 0, result.stdout + result.stderr
    text = readme(Path(result.stdout.splitlines()[-1]))
    wasi = pin("WASI_SDK_VERSION")
    f2c = (
        "https://web.cels.anl.gov/projects/petsc/download/externalpackages/"
        f"f2cblaslapack-{pin('F2CBLASLAPACK_VERSION')}.tar.gz"
    )
    sdk = (
        "https://github.com/WebAssembly/wasi-sdk/releases/download/"
        f"wasi-sdk-{wasi.split('.')[0]}/wasi-sdk-{wasi}-x86_64-linux.tar.gz"
    )
    for words in [
        f"the tag {pin('PETSC_VERSION')} of the git repository\n  https://gitlab.com/petsc/petsc.git",
        f"the tag {pin('LIBCEED_VERSION')} of the git repository\n  https://github.com/CEED/libCEED.git",
        f"{f2c}\n  (sha256 {pin('F2CBLASLAPACK_SHA256')})",
        f"{sdk}\n  (sha256 {pin('WASI_SDK_SHA256')})",
        f"the commit {pin('SBMLSIM_CORE_KERNEL_REV')} of the git repository",
    ]:
        assert words in text, words
    # The URLs are those the build fetches.
    fetch = (ROOT / "scripts" / "deps" / "fetch.sh").read_text()
    assert "https://gitlab.com/petsc/petsc.git" in fetch
    assert "https://github.com/CEED/libCEED.git" in fetch
    assert (
        "https://web.cels.anl.gov/projects/petsc/download/externalpackages/"
        "f2cblaslapack-$F2CBLASLAPACK_VERSION.tar.gz"
    ) in fetch
    assert (
        "https://github.com/WebAssembly/wasi-sdk/releases/download/"
        "wasi-sdk-${WASI_SDK_VERSION%%.*}/wasi-sdk-${WASI_SDK_VERSION}-x86_64-linux.tar.gz"
    ) in (ROOT / ".github" / "actions" / "deps" / "wasi-sdk.sh").read_text()


def test_the_readme_lists_the_wasi_patches_of_mmg_and_never_a_glob(tmp_path):
    root = tree(tmp_path)
    patches = root / "scripts" / "deps" / "patches"
    (patches / "mmg-wasi-0001-stand-in.patch").write_text("stand-in\n")
    result = run(root, VERSION, str(tmp_path / "a"))
    assert result.returncode == 0, result.stdout + result.stderr
    text = readme(Path(result.stdout.splitlines()[-1]))
    assert "  mmg-wasi-0001-stand-in.patch\n" in text
    # Without a patch of Mmg the list says so.
    for patch in patches.glob("mmg-*.patch"):
        patch.unlink()
    result = run(root, VERSION, str(tmp_path / "b"))
    assert result.returncode == 0, result.stdout + result.stderr
    text = readme(Path(result.stdout.splitlines()[-1]))
    assert "to Mmg:\n  (none)\n" in text
    assert "  mmg-[0-9]*.patch\n" not in text

"""Tests of scripts/contract/pack-wasm.sh, the packing of @voxstrata/wasm.

Run: uvx pytest -q scripts/tests/test_pack_wasm.py

They need Node and npm (else they skip), and npm's registry or its cache for `npm ci`. Most run
the script in a copy of the files it reads, with stand-ins for the build's modules and its
third-party notice; the test of the real package needs the build of scripts/wasm/build.sh
(target/wasm/artifacts.env) and the notice of scripts/licenses/notices.sh
(target/wasm/LICENSE-THIRD-PARTY), else it skips. wasm/js/test/packed.test.mjs runs the packed
package.
"""

import functools
import json
import os
import re
import shutil
import subprocess
import tarfile
import tomllib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
PACK = Path("scripts") / "contract" / "pack-wasm.sh"
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"][
    "version"
]
REV = re.search(
    r"^SBMLSIM_CORE_KERNEL_REV=(\S+)$",
    (ROOT / "deps" / "versions.env").read_text(),
    re.MULTILINE,
).group(1)
MAX_BYTES = 20_000_000
# The release asset the notice names: the sources of its LGPL part (scripts/release/sources.sh).
SOURCES_URL = (
    "https://github.com/matthiaskoenig/voxstrata/releases/download/"
    f"v{VERSION}/voxstrata-sources-{VERSION}.tar"
)
# Mmg's license, beside the notice in the package.
TEXTS = ["GPL-3.0.txt", "LGPL-3.0.txt"]
# A commit's author, whatever the machine's git configuration.
GIT_ENV = {
    "GIT_AUTHOR_NAME": "Test",
    "GIT_AUTHOR_EMAIL": "test@example.org",
    "GIT_COMMITTER_NAME": "Test",
    "GIT_COMMITTER_EMAIL": "test@example.org",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
}
# package.json's repository: the object form, its directory the package's source.
REPOSITORY = {
    "type": "git",
    "url": "git+https://github.com/matthiaskoenig/voxstrata.git",
    "directory": "wasm/js",
}
# The package's files, below package/ in the tarball.
FILES = {
    "package.json",
    "README.md",
    "LICENSE",
    "LICENSE-THIRD-PARTY",
    "GPL-3.0.txt",
    "LGPL-3.0.txt",
    "voxstrata.mjs",
    "voxstrata.d.ts",
    "pool.mjs",
    "kernel-worker.mjs",
    "voxstrata.wasm",
    "artifacts.env",
    "sbmlsim-core/compile.mjs",
    "sbmlsim-core/kernel.mjs",
    "sbmlsim-core/compiler.wasm",
    "sbmlsim-core/mathlib.wasm",
    "live/slab_h75.scene.json",
    "live/slab.scene.json",
    "live/demo.study.json",
    "live/spt_liver_cell.xml",
    "live/hcc/4nM.study.json",
    "live/hcc/scene.json",
    "live/hcc/hcc_lenvatinib.xml",
    "live/hcc/composition.json",
    "live/hcc/exclusive/4nM.study.json",
    "live/hcc/exclusive/scene.json",
    "live/hcc/exclusive/hcc_exclusive.xml",
    "live/hcc/exclusive/composition.json",
}
# The live inputs: <path in the package>: <path in the repository>.
LIVE = {
    "live/slab_h75.scene.json": "testdata/studies/lobules3d/slab_h75.scene.json",
    "live/slab.scene.json": "testdata/studies/lobules3d/slab.scene.json",
    "live/demo.study.json": "testdata/studies/live/demo.study.json",
    "live/spt_liver_cell.xml": "testdata/models/spt_liver_cell.xml",
    "live/hcc/4nM.study.json": "testdata/studies/hcc_browser/4nM.study.json",
    "live/hcc/scene.json": "testdata/studies/hcc_browser/scene.json",
    "live/hcc/hcc_lenvatinib.xml": "testdata/studies/hcc_browser/hcc_lenvatinib.xml",
    "live/hcc/composition.json": "testdata/studies/hcc_browser/composition.json",
    "live/hcc/exclusive/4nM.study.json": "testdata/studies/hcc_browser_exclusive/4nM.study.json",
    "live/hcc/exclusive/scene.json": "testdata/studies/hcc_browser_exclusive/scene.json",
    "live/hcc/exclusive/hcc_exclusive.xml": "testdata/studies/hcc_browser_exclusive/hcc_exclusive.xml",
    "live/hcc/exclusive/composition.json": "testdata/studies/hcc_browser_exclusive/composition.json",
}
SOURCES = [
    "voxstrata.mjs",
    "voxstrata.d.ts",
    "pool.mjs",
    "kernel-worker.mjs",
    "package.json",
    "package-lock.json",
    "tsconfig.json",
    "README.md",
]

needs_node = pytest.mark.skipif(
    shutil.which("node") is None or shutil.which("npm") is None, reason="no Node or npm"
)
# The build's record, its notice and sbmlsim-core's JavaScript beside wasm/js, which git ignores:
# a tree whose target/ outlived a sync without them (or a clean of wasm/js) has no whole build.
BUILD = [
    "target/wasm/artifacts.env",
    "target/wasm/LICENSE-THIRD-PARTY",
    "wasm/js/sbmlsim-core/compile.mjs",
    "wasm/js/sbmlsim-core/kernel.mjs",
]
# VOXSTRATA_REQUIRE_WASM_BUILD=1 (scripts/contract/build.sh when the build is there, and CI) makes a
# test which needs the build fail without it instead of skipping.
REQUIRE_BUILD = os.environ.get("VOXSTRATA_REQUIRE_WASM_BUILD") == "1"


def needs_build(test):
    """Skips the test without the whole build, or fails it under VOXSTRATA_REQUIRE_WASM_BUILD=1."""

    @functools.wraps(test)
    def wrapper(*args, **kwargs):
        missing = [rel for rel in BUILD if not (ROOT / rel).is_file()]
        if missing:
            message = f"no build (scripts/wasm/build.sh): {', '.join(missing)} missing"
            if REQUIRE_BUILD:
                pytest.fail(
                    f"{message}, and VOXSTRATA_REQUIRE_WASM_BUILD=1 requires it"
                )
            pytest.skip(message)
        return test(*args, **kwargs)

    return wrapper


def pack(
    root: Path, *args: str, tmp: Path | None = None, env: dict[str, str] | None = None
) -> subprocess.CompletedProcess:
    """Runs root's pack-wasm.sh with `args`, staging under `tmp`, with `env` added (and without
    the caller's VOXSTRATA_REQUIRE_COMMIT unless `env` sets it)."""
    base = {k: v for k, v in os.environ.items() if k != "VOXSTRATA_REQUIRE_COMMIT"}
    env = {**base, **({"TMPDIR": str(tmp)} if tmp else {}), **(env or {})}
    return subprocess.run(
        ["bash", str(root / PACK), *args],
        check=False,
        capture_output=True,
        text=True,
        timeout=600,
        env=env,
    )


def tree(tmp_path: Path, *, build: bool = True) -> Path:
    """The files pack-wasm.sh reads, with stand-ins for the modules of the build and its
    notice."""
    root = tmp_path / "repo"
    texts = [f"scripts/licenses/texts/{name}" for name in TEXTS]
    for rel in [str(PACK), "deps/versions.env", "LICENSE", *texts, *LIVE.values()]:
        (root / rel).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / rel, root / rel)
    js = root / "wasm" / "js"
    js.mkdir(parents=True)
    for name in SOURCES:
        shutil.copy2(ROOT / "wasm" / "js" / name, js / name)
    if not build:
        return root
    core = js / "sbmlsim-core"
    core.mkdir()
    for name in ["compile.mjs", "kernel.mjs"]:
        (core / name).write_text(f"// stand-in for sbmlsim-core's {name}\n")
    (core / "REV").write_text(f"{REV}\n")
    modules = root / "deps" / "install" / "sbmlsim-js"
    modules.mkdir(parents=True)
    for name in ["compiler.wasm", "mathlib.wasm"]:
        (modules / name).write_bytes(b"\0asm\1\0\0\0")
    (modules / "REV").write_text(f"{REV}\n")
    wasm = root / "target" / "wasm"
    wasm.mkdir(parents=True)
    (wasm / "voxstrata.wasm").write_bytes(b"\0asm\1\0\0\0")
    os.chmod(wasm / "voxstrata.wasm", 0o755)
    (wasm / "LICENSE-THIRD-PARTY").write_text(
        f"stand-in for the notice of @voxstrata/wasm {VERSION}\nsources: {SOURCES_URL}\n"
    )
    (wasm / "artifacts.env").write_text(
        "# a build's artifacts.env\n"
        f"VOXSTRATA_WASM={wasm / 'voxstrata.wasm'}\n"
        f"SBMLSIM_COMPILER={modules / 'compiler.wasm'}\n"
        f"SBMLSIM_MATHLIB={modules / 'mathlib.wasm'}\n"
    )
    return root


def members(tarball: Path) -> dict[str, tarfile.TarInfo]:
    with tarfile.open(tarball) as tar:
        return {
            m.name.removeprefix("package/"): m for m in tar.getmembers() if m.isfile()
        }


def read(tarball: Path, name: str) -> str:
    with tarfile.open(tarball) as tar:
        return tar.extractfile(f"package/{name}").read().decode()


def test_usage_errors_exit_2(tmp_path):
    for args in [(), ("a", "b")]:
        result = pack(ROOT, *args)
        assert result.returncode == 2
        assert "usage" in result.stderr


def test_a_missing_build_exits_2(tmp_path):
    root = tree(tmp_path, build=False)
    result = pack(root, str(tmp_path / "out"), tmp=tmp_path)
    assert result.returncode == 2
    assert (
        "target/wasm/artifacts.env: missing; run scripts/wasm/build.sh" in result.stderr
    )


@needs_node
def test_the_package_holds_the_build_and_the_live_inputs(tmp_path):
    root = tree(tmp_path)
    out = tmp_path / "out"
    result = pack(root, str(out), tmp=tmp_path)
    assert result.returncode == 0, result.stdout + result.stderr
    tarball = Path(result.stdout.splitlines()[-1])
    assert tarball == out / f"voxstrata-wasm-{VERSION}.tgz"
    files = members(tarball)
    assert set(files) == FILES
    assert all(m.mode & 0o111 == 0 for m in files.values())
    for name, rel in LIVE.items():
        assert read(tarball, name) == (ROOT / rel).read_text(), name
    package = json.loads(read(tarball, "package.json"))
    assert package["name"] == "@voxstrata/wasm"
    assert package["version"] == VERSION
    assert "private" not in package
    assert package["publishConfig"] == {"access": "public"}
    # The object form npm's publish keeps as it is (it rewrites the shorthand
    # "github:owner/repo", with a warning), which provenance compares with the workflow's
    # repository.
    assert package["repository"] == REPOSITORY
    # The modules link libraries under their own licenses, and the cell model is CC BY-SA 4.0.
    # The licenses of the notice (scripts/licenses/notices.sh holds them to each other; the real
    # build's test below compares the packed two).
    assert (
        package["license"]
        == json.loads((ROOT / "wasm/js/package.json").read_text())["license"]
    )
    # The notice of the build as it is, and Mmg's license texts beside it.
    assert (
        read(tarball, "LICENSE-THIRD-PARTY")
        == (root / "target" / "wasm" / "LICENSE-THIRD-PARTY").read_text()
    )
    for name in TEXTS:
        assert (
            read(tarball, name) == (ROOT / "scripts/licenses/texts" / name).read_text()
        )
    # The build record: paths relative to the package, not the build machine's.
    record = dict(
        line.split("=", 1)
        for line in read(tarball, "artifacts.env").splitlines()
        if line and not line.startswith("#")
    )
    commit = record.pop("VOXSTRATA_COMMIT")
    assert commit == "unknown" or re.fullmatch(r"[0-9a-f]{12}", commit), commit
    assert record == {
        "VOXSTRATA_VERSION": VERSION,
        "SBMLSIM_CORE_REV": REV,
        "VOXSTRATA_WASM": "voxstrata.wasm",
        "SBMLSIM_COMPILER": "sbmlsim-core/compiler.wasm",
        "SBMLSIM_MATHLIB": "sbmlsim-core/mathlib.wasm",
    }


def test_a_missing_notice_exits_2(tmp_path):
    root = tree(tmp_path)
    (root / "target" / "wasm" / "LICENSE-THIRD-PARTY").unlink()
    result = pack(root, str(tmp_path / "out"), tmp=tmp_path)
    assert result.returncode == 2
    assert (
        "target/wasm/LICENSE-THIRD-PARTY: missing; run scripts/licenses/notices.sh"
        in result.stderr
    )


@needs_node
def test_a_notice_of_another_version_is_stale(tmp_path):
    # The notice names the sources asset of its version: one of another version is not this
    # package's.
    root = tree(tmp_path)
    (root / "target" / "wasm" / "LICENSE-THIRD-PARTY").write_text(
        SOURCES_URL.replace(VERSION, "0.0.1") + "\n"
    )
    out = tmp_path / "out"
    result = pack(root, str(out), tmp=tmp_path)
    assert result.returncode == 1
    assert f"does not name {SOURCES_URL}: it is stale" in result.stderr
    assert not out.exists() or not any(out.iterdir())


@needs_node
def test_an_unknown_commit_is_refused_when_one_is_required(tmp_path):
    # The copy is no git checkout: its commit is unknown, which VOXSTRATA_REQUIRE_COMMIT=1 (the
    # release workflow) refuses before anything is staged.
    root = tree(tmp_path)
    out = tmp_path / "out"
    result = pack(root, str(out), tmp=tmp_path, env={"VOXSTRATA_REQUIRE_COMMIT": "1"})
    assert result.returncode == 1, result.stdout + result.stderr
    assert "the commit is unknown" in result.stderr
    assert not out.exists() or not any(out.iterdir())
    # In a checkout the package records its commit.
    env = {**os.environ, **GIT_ENV}
    for args in (["init", "-q"], ["add", "-A"], ["commit", "-q", "-m", "init"]):
        subprocess.run(
            ["git", *args], cwd=root, env=env, check=True, capture_output=True
        )
    head = subprocess.run(
        ["git", "rev-parse", "--short=12", "HEAD"],
        cwd=root,
        check=True,
        capture_output=True,
        text=True,
    ).stdout.strip()
    result = pack(root, str(out), tmp=tmp_path, env={"VOXSTRATA_REQUIRE_COMMIT": "1"})
    assert result.returncode == 0, result.stdout + result.stderr
    record = read(Path(result.stdout.splitlines()[-1]), "artifacts.env")
    assert f"VOXSTRATA_COMMIT={head}\n" in record


@needs_node
def test_sbmlsim_core_of_another_revision_is_stale(tmp_path):
    root = tree(tmp_path)
    (root / "wasm" / "js" / "sbmlsim-core" / "REV").write_text("0" * 40 + "\n")
    out = tmp_path / "out"
    result = pack(root, str(out), tmp=tmp_path)
    assert result.returncode == 1
    assert f"{'0' * 40}, not SBMLSIM_CORE_KERNEL_REV {REV}" in result.stderr
    assert "the build is stale" in result.stderr
    assert not out.exists() or not any(out.iterdir())


@needs_node
def test_an_export_the_package_does_not_hold_fails(tmp_path):
    root = tree(tmp_path)
    manifest = root / "wasm" / "js" / "package.json"
    package = json.loads(manifest.read_text())
    package["exports"]["./voxel.wasm"] = "./voxel.wasm"
    manifest.write_text(json.dumps(package, indent=2) + "\n")
    out = tmp_path / "out"
    result = pack(root, str(out), tmp=tmp_path)
    assert result.returncode == 1
    assert "exports ./voxel.wasm, which the package does not hold" in result.stderr
    assert not out.exists() or not any(out.iterdir())


@needs_node
def test_a_package_over_20_mb_is_refused_and_removed(tmp_path):
    root = tree(tmp_path)
    (root / "target" / "wasm" / "voxstrata.wasm").write_bytes(
        os.urandom(MAX_BYTES + 1_000_000)
    )
    out = tmp_path / "out"
    result = pack(root, str(out), tmp=tmp_path)
    assert result.returncode == 1
    assert f"over {MAX_BYTES} (20 MB); removed" in result.stderr
    assert not any(out.iterdir())


@needs_node
@needs_build
def test_the_build_packs_within_the_budget(tmp_path):
    out = tmp_path / "out"
    result = pack(ROOT, str(out), tmp=tmp_path)
    assert result.returncode == 0, result.stdout + result.stderr
    tarball = Path(result.stdout.splitlines()[-1])
    assert tarball == out / f"voxstrata-wasm-{VERSION}.tgz"
    assert tarball.stat().st_size <= MAX_BYTES
    files = members(tarball)
    assert set(files) == FILES
    # sbmlsim-core's modules are real ones (not the stand-ins of the tests above).
    assert files["voxstrata.wasm"].size > 1_000_000
    assert files["sbmlsim-core/compiler.wasm"].size > 1_000_000
    # The generated notice: the sources asset of this version, the hand entries (Mmg under the
    # LGPL among them) and the cell model's CC BY-SA 4.0.
    notice = read(tarball, "LICENSE-THIRD-PARTY")
    entries = tomllib.loads(
        (ROOT / "scripts" / "licenses" / "hand-entries.toml").read_text()
    )["entry"]
    for words in [
        SOURCES_URL,
        *(f"{entry['name']} {entry['version']}: " for entry in entries),
        "LGPL-3.0-or-later",
        "CC BY-SA 4.0",
        "live/spt_liver_cell.xml",
        "3.1. compiler.wasm",
        "3.2. mathlib.wasm",
    ]:
        assert words in notice, words
    # The package's license expression: an AND of exactly the licenses the notice names.
    start = notice.index("(the `license` of package.json):\n\n")
    named = notice[start : notice.index("\n\nThe parts below:", start)].split(":", 1)[1]
    package = json.loads(read(tarball, "package.json"))
    assert set(" ".join(named.split()).split(" AND ")) == set(
        package["license"].split(" AND ")
    )

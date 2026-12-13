"""Tests of scripts/licenses/notices.sh, the third-party notice of @voxstrata/wasm.

Run: uvx pytest -q scripts/tests/test_notices.py

The checks of the hand entries run in a copy of the files the script reads. The tests of a run of
cargo-about need cargo and cargo-about at the pinned version on PATH (else they skip): the gate of
the allowed licenses on a scratch crate with a path dependency under AGPL-3.0-only (no network),
the package's license expression against the notice's licenses, and the notice of the real build,
twice and then with the network blocked and CARGO_NET_OFFLINE=true (cargo's cache alone).
"""

import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
NOTICES = Path("scripts") / "licenses" / "notices.sh"
# What notices.sh reads, but the crates.
FILES = [
    "about.toml",
    "about.hbs",
    "deps/versions.env",
    "rust-toolchain.toml",
    "wasm/js/package.json",
]
PACKAGE = json.loads((ROOT / "wasm" / "js" / "package.json").read_text())
# Every proxy at a port nothing listens on: cargo, git and Python's HTTP clients take them, so no
# request leaves the machine.
NO_NETWORK = {
    name: "http://127.0.0.1:9"
    for name in [
        "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy",
        "CARGO_HTTP_PROXY",
    ]
} | {"NO_PROXY": "", "no_proxy": ""}  # fmt: skip
# Offline use of notices.sh: cargo takes its cache alone (its `cargo fetch` too), with no network.
OFFLINE = NO_NETWORK | {"CARGO_NET_OFFLINE": "true"}
ENTRIES = tomllib.loads(
    (ROOT / "scripts" / "licenses" / "hand-entries.toml").read_text()
)["entry"]
VERSION = json.loads((ROOT / "wasm" / "js" / "package.json").read_text())["version"]
SOURCES_URL = (
    "https://github.com/matthiaskoenig/voxstrata/releases/download/"
    f"v{VERSION}/voxstrata-sources-{VERSION}.tar"
)


def run(
    root: Path, *args: str, env: dict[str, str] | None = None
) -> subprocess.CompletedProcess:
    return subprocess.run(
        [shutil.which("bash"), str(root / NOTICES), *args],
        check=False,
        capture_output=True,
        text=True,
        timeout=900,
        env={**os.environ, **(env or {})},
    )


PINNED = run(ROOT, "--cargo-about-version").stdout.strip()


def have_cargo_about() -> bool:
    if shutil.which("cargo") is None or shutil.which("cargo-about") is None:
        return False
    version = subprocess.run(
        ["cargo-about", "--version"], capture_output=True, text=True, check=False
    ).stdout.split()
    return version[-1:] == [PINNED]


needs_cargo_about = pytest.mark.skipif(
    not have_cargo_about(),
    reason=f"no cargo and cargo-about {PINNED} on PATH "
    f"(cargo install --locked --features cli cargo-about@{PINNED})",
)


def tree(tmp_path: Path) -> Path:
    """A copy of what notices.sh reads, without the crates."""
    root = tmp_path / "repo"
    shutil.copytree(ROOT / "scripts" / "licenses", root / "scripts" / "licenses")
    for rel in FILES:
        (root / rel).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / rel, root / rel)
    return root


def crate(dir: Path, name: str, license: str, dependency: str | None = None) -> None:
    (dir / "src").mkdir(parents=True)
    (dir / "src" / "lib.rs").write_text("")
    manifest = (
        f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2024"\n'
        f'license = "{license}"\npublish = false\n'
    )
    if dependency:
        manifest += f'\n[workspace]\n\n[dependencies]\n{dependency} = {{ path = "../{dependency}" }}\n'
    (dir / "Cargo.toml").write_text(manifest)


def test_the_script_is_executable():
    # CI runs it as a program.
    assert os.access(ROOT / NOTICES, os.X_OK)


def test_usage_errors_exit_2():
    for args in [(), ("a", "b"), ("--bogus",), ("",)]:
        result = run(ROOT, *args)
        assert result.returncode == 2, args
        assert "usage" in result.stderr


def test_the_pinned_version_of_cargo_about():
    assert re.fullmatch(r"\d+\.\d+\.\d+", PINNED), PINNED


def test_a_version_other_than_its_pin_fails_the_check(tmp_path):
    # Checked before cargo-about runs: no cargo needed.
    root = tree(tmp_path)
    entries = root / "scripts" / "licenses" / "hand-entries.toml"
    petsc = next(entry for entry in ENTRIES if entry["name"] == "PETSc")
    text = entries.read_text()
    assert f'version = "{petsc["version"]}"' in text
    entries.write_text(
        text.replace(f'version = "{petsc["version"]}"', 'version = "v3.99.0"', 1)
    )
    result = run(root, "--check")
    assert result.returncode == 1, result.stdout + result.stderr
    assert (
        f"hand entry PETSc: version v3.99.0, but its pin {petsc['pin']} is {petsc['version']}"
        in result.stderr
    )
    out = tmp_path / "notice"
    assert run(root, str(out)).returncode == 1
    assert not out.exists()


def test_a_missing_text_fails_the_check(tmp_path):
    root = tree(tmp_path)
    (root / "scripts" / "licenses" / "texts" / "LGPL-3.0.txt").unlink()
    result = run(root, "--check")
    assert result.returncode == 1, result.stdout + result.stderr
    assert (
        "hand entry Mmg: its text LGPL-3.0.txt is missing from scripts/licenses/texts"
        in result.stderr
    )


def test_without_cargo_about_it_names_the_install_command(tmp_path):
    root = tree(tmp_path)
    bin = tmp_path / "bin"
    bin.mkdir()
    (bin / "cargo").write_text("#!/bin/sh\nexit 0\n")
    (bin / "cargo").chmod(0o755)
    path = f"{bin}:{Path(shutil.which('python3')).parent}"
    install = f"cargo install --locked --features cli cargo-about@{PINNED}"
    result = run(root, "--check", env={"PATH": path})
    assert result.returncode == 2, result.stdout + result.stderr
    assert f"no cargo-about on PATH; install it: {install}" in result.stderr
    # Another version is no better: the notice would differ.
    (bin / "cargo-about").write_text("#!/bin/sh\necho cargo-about 0.0.1\n")
    (bin / "cargo-about").chmod(0o755)
    result = run(root, "--check", env={"PATH": path})
    assert result.returncode == 2, result.stdout + result.stderr
    assert f"cargo-about 0.0.1 on PATH, not the pinned {PINNED}" in result.stderr
    assert install in result.stderr


def test_without_rustc_vendoring_names_it(tmp_path):
    # --vendor-rust-notices asks rustc for the toolchain's sysroot, and needs no cargo-about: on
    # a PATH of python3 alone it exits 2 with a message, not a traceback.
    root = tree(tmp_path)
    bin = tmp_path / "bin"
    bin.mkdir()
    (bin / "python3").symlink_to(Path(shutil.which("python3")).resolve())
    result = run(root, "--vendor-rust-notices", env={"PATH": str(bin)})
    assert result.returncode == 2, result.stdout + result.stderr
    assert result.stderr == "no rustc on PATH: install Rust (rustup)\n"


@needs_cargo_about
def test_a_crate_outside_the_allowed_licenses_fails(tmp_path):
    # The tree's wasm crate depends on a crate under AGPL-3.0-only, by path: no network.
    root = tree(tmp_path)
    crates = root / "crates"
    crate(crates / "agpl-dep", "agpl-dep", "AGPL-3.0-only")
    crate(crates / "voxstrata-wasm", "voxstrata-wasm", "MIT", dependency="agpl-dep")
    subprocess.run(
        ["cargo", "generate-lockfile", "--offline", "--quiet"],
        cwd=crates / "voxstrata-wasm",
        check=True,
        capture_output=True,
    )
    out = tmp_path / "notice"
    result = run(root, str(out))
    assert result.returncode == 1, result.stdout + result.stderr
    assert "agpl-dep 0.1.0 (AGPL-3.0-only)" in result.stderr
    assert not out.exists()
    assert run(root, "--check").returncode == 1


def notices_module():
    """scripts/licenses/notices.py as a module, for its checks on fixtures. Its directory goes on
    sys.path, as when it runs as a script: it imports attribution.py beside it."""
    licenses = str(ROOT / "scripts" / "licenses")
    if licenses not in sys.path:
        sys.path.insert(0, licenses)
    spec = importlib.util.spec_from_file_location(
        "notices", ROOT / "scripts" / "licenses" / "notices.py"
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@pytest.mark.parametrize(
    "engine", ["sbmlsim-csolvers", "sbmlsim-host", "sbmlsim-batch"]
)
def test_a_module_with_sbmlsim_cores_engine_fails(engine):
    # The listing of cargo-about for a module, with one crate of the engine among its crates.
    notices = notices_module()
    crates = [("sbmlsim-fit", "0.80.0"), (engine, "0.80.0"), ("libm", "0.2.16")]
    listing = {"crates": [{"package": {"name": n, "version": v}} for n, v in crates]}
    with pytest.raises(notices.Failed) as failed:
        notices.check_engine(listing, "compiler.wasm")
    assert str(failed.value) == (
        f"the crates of compiler.wasm hold {engine} 0.80.0, sbmlsim-core's engine (SUNDIALS and "
        "KLU, LGPL-2.1-or-later): the MIT clarification of sbmlsim-fit and sbmlsim-petab in "
        "about.toml is no longer valid"
    )
    notices.check_engine({"crates": listing["crates"][::2]}, "compiler.wasm")


@needs_cargo_about
def test_the_wasm_build_with_sbmlsim_cores_engine_fails(tmp_path):
    # The tree's wasm crate depends on a stand-in sbmlsim-host, by path: no network.
    root = tree(tmp_path)
    crates = root / "crates"
    crate(crates / "sbmlsim-host", "sbmlsim-host", "MIT")
    crate(crates / "voxstrata-wasm", "voxstrata-wasm", "MIT", dependency="sbmlsim-host")
    subprocess.run(
        ["cargo", "generate-lockfile", "--offline", "--quiet"],
        cwd=crates / "voxstrata-wasm",
        check=True,
        capture_output=True,
    )
    result = run(root, "--check")
    assert result.returncode == 1, result.stdout + result.stderr
    assert (
        "the crates of voxstrata.wasm hold sbmlsim-host 0.1.0, sbmlsim-core's engine"
        in result.stderr
    )
    assert "about.toml is no longer valid" in result.stderr


def between(text: str, start: str, end: str | None = None) -> str:
    begin = text.index(start) + len(start)
    return text[begin : text.index(end, begin)] if end else text[begin:]


def crates_of(part: str) -> set[tuple[str, str]]:
    listing = part[
        : part.index("The license texts, each with the crates it applies to:")
    ]
    return set(re.findall(r"^- (\S+) (\S+): ", listing, re.MULTILINE))


def listing(*crates: tuple[str, str, list[str | None]]) -> dict:
    """cargo-about's JSON for crates (name, version, the source paths of their texts)."""
    licenses = [
        {
            "id": "MIT",
            "source_path": path,
            "used_by": [{"crate": {"name": name, "version": version}}],
        }
        for name, version, paths in crates
        for path in paths
    ]
    return {
        "crates": [{"package": {"name": n, "version": v}} for n, v, _ in crates],
        "licenses": licenses,
    }


def test_check_crates_takes_each_crates_own_texts():
    notices = notices_module()
    registry = "/home/u/.cargo/registry/src/index.crates.io-0/anyhow-1.0.0/LICENSE-MIT"
    vendored = str(ROOT / "scripts" / "licenses" / "texts" / "rstar-LICENSE-MIT.txt")
    # A scanned text (absolute, in the package), a clarified one (relative to the crate) and a
    # vendored one (scripts/licenses/texts) pass.
    assert (
        notices.check_crates(
            listing(
                ("anyhow", "1.0.0", [registry]),
                ("schemars", "1.2.3", ["LICENSE"]),
                ("rstar", "0.14.0", [vendored]),
            )
        )
        == 3
    )
    cases = {
        "no text": (
            listing(("anyhow", "1.0.0", [])),
            "anyhow 1.0.0: no license text",
        ),
        "canonical text": (
            listing(("anyhow", "1.0.0", [None])),
            (
                "anyhow 1.0.0: no license file of its own (cargo-about's canonical text); "
                "clarify it in about.toml"
            ),
        ),
        # schemars is clarified in about.toml: a scanned text means the clarification failed.
        "clarification": (
            listing(("schemars", "1.2.3", [registry.replace("anyhow", "schemars")])),
            (
                "schemars 1.2.3: its clarification in about.toml does not apply (a changed file or "
                "a new version): cargo-about scanned the crate instead"
            ),
        ),
    }
    for case, (crates, message) in cases.items():
        with pytest.raises(notices.Failed) as failed:
            notices.check_crates(crates)
        assert str(failed.value) == message, case


@needs_cargo_about
def test_stale_notices_of_the_rust_standard_library_fail(tmp_path):
    # The tree's crates are the repository's; its vendored COPYRIGHT-library.html is not the
    # toolchain's, by one byte which changes nothing of its text.
    root = tree(tmp_path)
    for name in ["crates", "Cargo.toml", "Cargo.lock", "LICENSE"]:
        (root / name).symlink_to(ROOT / name)
    vendored = ROOT / "scripts" / "licenses" / "texts" / "Rust-COPYRIGHT-library.html"
    html = root / "scripts" / "licenses" / "texts" / "Rust-COPYRIGHT-library.html"
    html.write_bytes(html.read_bytes() + b" ")
    notices = notices_module()
    assert notices.html_text(html.read_text()) == notices.html_text(
        vendored.read_text()
    )
    result = run(root, "--check")
    assert result.returncode == 1, result.stdout + result.stderr
    assert (
        "scripts/licenses/texts/Rust-COPYRIGHT-library.html: not the notices of the Rust "
        "toolchain"
    ) in result.stderr
    assert "notices.sh --vendor-rust-notices" in result.stderr
    # Vendored again, as the toolchain has it, they pass.
    result = run(root, "--vendor-rust-notices")
    assert result.returncode == 0, result.stdout + result.stderr
    assert html.read_bytes() == vendored.read_bytes()
    result = run(root, "--check")
    assert result.returncode == 0, result.stdout + result.stderr


def test_an_html_text_goes_into_the_notice_as_text():
    # The vendored COPYRIGHT-library.html is HTML; the notice holds its text: the summary of a
    # file as its heading, the notices of <pre> verbatim, no tag left.
    notices = notices_module()
    text = notices.text_of("Rust-COPYRIGHT-library.html")
    assert "<pre>" not in text and "</details>" not in text
    assert re.search(r"^--- .+ ---$", text, re.MULTILINE)
    assert re.search(r"^📦 dlmalloc-\d", text, re.MULTILINE)
    assert (
        notices.html_text(
            "<html><head><title>t</title></head><body><details><summary>a.rs</summary>"
            "<p>Copyright\n  A &amp; B</p><pre>  MIT\n  text</pre></details></body></html>"
        )
        == "--- a.rs ---\n\nCopyright A & B\n\n  MIT\n  text\n"
    )


@needs_cargo_about
def test_a_package_license_other_than_the_notices_fails(tmp_path):
    # The tree's crates are the repository's; its package.json names Zlib no more and GPL-2.0-only.
    root = tree(tmp_path)
    shutil.copy2(ROOT / "LICENSE", root / "LICENSE")
    # The workspace the crates inherit their package keys from, beside them.
    for name in ["crates", "Cargo.toml", "Cargo.lock"]:
        (root / name).symlink_to(ROOT / name)
    manifest = root / "wasm" / "js" / "package.json"
    package = json.loads(manifest.read_text())
    package["license"] = (
        package["license"].replace(" AND Zlib", "") + " AND GPL-2.0-only"
    )
    manifest.write_text(json.dumps(package, indent=2) + "\n")
    result = run(root, "--check")
    assert result.returncode == 1, result.stdout + result.stderr
    assert (
        "the license of wasm/js/package.json is not the licenses of the notice: it lacks Zlib; "
        "it names GPL-2.0-only, which the notice does not"
    ) in result.stderr
    package["license"] = "MIT OR Apache-2.0"
    manifest.write_text(json.dumps(package, indent=2) + "\n")
    result = run(root, "--check")
    assert result.returncode == 1, result.stdout + result.stderr
    assert "is not a plain AND of licenses" in result.stderr


@needs_cargo_about
def test_the_notice_is_deterministic_and_whole(tmp_path):
    first, second = (
        tmp_path / "a" / "LICENSE-THIRD-PARTY",
        tmp_path / "b" / "LICENSE-THIRD-PARTY",
    )
    for out in (first, second):
        result = run(ROOT, str(out))
        assert result.returncode == 0, result.stdout + result.stderr
    notice = first.read_bytes()
    assert notice == second.read_bytes()
    text = notice.decode()
    assert "\r" not in text
    assert text.endswith("\n") and not text.endswith("\n\n")
    assert not re.search(r"@[A-Z_]+@", text) and "@MODELS" not in text
    assert SOURCES_URL in text
    # The cell model of live/ with its attribution of scripts/licenses/models.txt.
    assert notices_module().attribution.blocks()["spt_liver_cell.xml"] in text
    # The licenses the notice names are the package's license expression.
    named = between(
        text, "(the `license` of package.json):\n\n", "\n\nThe parts below:"
    )
    assert set(" ".join(named.split()).split(" AND ")) == set(
        PACKAGE["license"].split(" AND ")
    )
    part1 = between(
        text, "\n1. The Rust crates of voxstrata.wasm\n", "\n2. The C libraries"
    )
    part2 = between(
        text, "\n2. The C libraries", "\n3. The Rust crates of sbmlsim-core"
    )
    compiler = between(text, "\n3.1. compiler.wasm\n", "\n3.2. mathlib.wasm\n")
    mathlib = between(text, "\n3.2. mathlib.wasm\n")
    # Every hand entry, in order, with each of its texts verbatim.
    at = 0
    for entry in ENTRIES:
        heading = f"{entry['name']} {entry['version']}: {entry['license']}\n"
        assert heading in part2[at:], entry["name"]
        at = part2.index(heading, at)
        for name in entry["texts"]:
            # An HTML text as text.
            body = notices_module().text_of(name).rstrip("\n")
            assert f"--- {name} ---\n\n{body}\n" in part2, name
    # Every crate of the wasm build, as cargo lists them: none else, and each but those cargo
    # builds only for the build machine, as dependencies of procedural macros (which run in the
    # compiler, so that no part of them is in the module).
    tree = subprocess.run(
        [
            "cargo", "tree", "--locked", "--manifest-path",
            str(ROOT / "crates" / "voxstrata-wasm" / "Cargo.toml"),
            "--target", "wasm32-wasip1", "-e", "normal", "--prefix", "depth",
        ],
        cwd=ROOT, check=True, capture_output=True, text=True,
    ).stdout  # fmt: skip
    listed, linked = set(), set()
    macros: list[bool] = []  # per depth of the current path: a procedural macro
    for line in tree.splitlines():
        match = re.match(r"(\d+)(\S+) v(\S+)", line)
        if match is None:
            continue
        depth, crate = int(match.group(1)), (match.group(2), match.group(3))
        del macros[depth:]
        listed.add(crate)
        if not any(macros):
            linked.add(crate)
        macros.append("(proc-macro)" in line)
    crates = crates_of(part1)
    assert len(linked) > 50
    assert linked <= crates, sorted(linked - crates)
    assert crates <= listed, sorted(crates - listed)
    # sbmlsim-core's modules, each with its crates and their texts: the compiler with MiniJinja,
    # mathlib with libm and ARM optimized-routines' MIT license.
    core = {name for name, _ in crates_of(compiler)}
    assert {"sbmlsim-wasm", "sbmlsim-mathlib", "minijinja", "minijinja-contrib"} <= core
    assert {name for name, _ in crates_of(mathlib)} == {"sbmlsim-mathlib", "libm"}
    assert "Copyright (c) 1999-2022, Arm Limited." in mathlib
    assert "Apache License" in compiler
    # The Rust standard library's own crates, in part 2 with their notices: dlmalloc, the
    # allocator of compiler.wasm and mathlib.wasm (wasm32-unknown-unknown), wasip1 and libc of
    # voxstrata.wasm (wasm32-wasip1), and hashbrown of every module.
    std = next(entry for entry in ENTRIES if entry["name"] == "Rust standard library")
    rust = between(part2, f"\nRust standard library {std['version']}: ")
    for crate in [
        "dlmalloc",
        "wasip1",
        "libc",
        "hashbrown",
        "rustc-demangle",
        "cfg-if",
    ]:
        assert re.search(rf"^📦 {crate}-\d", rust, re.MULTILINE), crate
    assert "--- LICENSE-MIT ---" in between(rust, "📦 dlmalloc-", "📦 ")
    # The check of the same tree passes.
    result = run(ROOT, "--check")
    assert result.returncode == 0, result.stdout + result.stderr
    assert (
        f"voxstrata.wasm {len(crates)} crates, compiler.wasm {len(crates_of(compiler))} crates, "
        f"mathlib.wasm 2 crates, {len(ENTRIES)} hand entries"
    ) in result.stdout


@needs_cargo_about
def test_the_notice_needs_no_network(tmp_path):
    # Once cargo's cache holds the crates (the run before), the check and the notice need no
    # network with CARGO_NET_OFFLINE=true: every proxy points at a closed port, which a request
    # through it fails on.
    online = tmp_path / "online"
    result = run(ROOT, str(online))
    assert result.returncode == 0, result.stdout + result.stderr
    blocked = subprocess.run(
        ["cargo", "search", "--limit", "1", "serde"],
        check=False, cwd=tmp_path, capture_output=True, text=True, timeout=300,
        env={**os.environ, **NO_NETWORK},
    )  # fmt: skip
    assert blocked.returncode != 0, "the network is not blocked"
    result = run(ROOT, "--check", env=OFFLINE)
    assert result.returncode == 0, result.stdout + result.stderr
    offline = tmp_path / "offline"
    result = run(ROOT, str(offline), env=OFFLINE)
    assert result.returncode == 0, result.stdout + result.stderr
    assert offline.read_bytes() == online.read_bytes()

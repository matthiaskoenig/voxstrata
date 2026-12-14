#!/usr/bin/env python3
"""The third-party notice of @voxstrata/wasm, LICENSE-THIRD-PARTY (scripts/licenses/notices.sh).

Usage:
  notices.sh <out file>              writes the notice
  notices.sh --check                 the checks of the notice, without writing it
  notices.sh --cargo-about-version   prints the pinned version of cargo-about (CI installs it)
  notices.sh --vendor-rust-notices   copies the notices of the Rust standard library of the
                                     toolchain of rust-toolchain.toml into scripts/licenses/texts

The notice is the preamble (scripts/licenses/preamble.txt), then:
1. cargo-about's rendering (about.hbs, about.toml) of the crates of crates/voxstrata-wasm/Cargo.lock
   as cargo resolves them for wasm32-wasip1 with the default features (those of
   scripts/wasm/build.sh);
2. the hand entries of scripts/licenses/hand-entries.toml in their order, each with its texts of
   scripts/licenses/texts verbatim (an HTML text, the Rust standard library's
   COPYRIGHT-library.html, converted to plain text);
3. cargo-about's rendering of the crates of sbmlsim-core's compiler.wasm (sbmlsim-wasm with its
   default features) and mathlib.wasm (sbmlsim-mathlib), for wasm32-unknown-unknown, from the
   checkout of sbmlsim-core which the wasm build's crates come from (which must be
   SBMLSIM_CORE_KERNEL_REV of deps/versions.env, the revision of those modules).
In the preamble, `@MODELS spt_liver_cell.xml@` is the model's attribution of
scripts/licenses/models.txt (attribution.py beside this script), @VERSION@ the version of
wasm/js/package.json, @SOURCES_URL@ the URL of the release's sources asset
(scripts/release/sources.sh), @SBMLSIM_CORE_REV@ sbmlsim-core's revision and @LICENSES@ the
licenses the notice names: MIT (the package's LICENSE) and CC-BY-SA-4.0 (the cell model), the
licenses of the crates' texts, and the `uses` of the hand entries. The same tree gives the same
bytes: cargo-about runs with --frozen, and every text it takes is in a crate's package or checkout
or in scripts/licenses/texts. Before cargo-about, `cargo fetch --locked` (every target, as
cargo-about's `cargo metadata --frozen` needs) fills cargo's cache for each workspace read: that of
crates/voxstrata-wasm and sbmlsim-core's checkout. Offline, with CARGO_NET_OFFLINE=true (which
cargo honours), the fetch takes the cache alone and fails on a crate it lacks.

Exit 1, naming what fails, when:
- a hand entry's version is not the value of its pin, one of its texts is missing, or one of its
  `uses` is no term of its license expression;
- the vendored notices of the Rust standard library (RUST_NOTICES) are not those of the toolchain
  of rust-toolchain.toml (share/doc/rust of its sysroot);
- a crate's license falls outside the allowed set (`accepted` of about.toml);
- a crate has no license text, or takes cargo-about's canonical text for want of its own;
- a clarification of about.toml (or a workaround) no longer applies, so that cargo-about would
  fall back to its scan of the crate (a changed file, a new version);
- the crates' sbmlsim-core is not SBMLSIM_CORE_KERNEL_REV, or its Rust toolchain not ours;
- the crates of a module hold sbmlsim-core's engine (sbmlsim-csolvers, sbmlsim-host or
  sbmlsim-batch), whose C library (SUNDIALS) the notice has no entry for;
- the `license` of wasm/js/package.json is not an AND of exactly the licenses the notice names;
- the preamble names a model which scripts/licenses/models.txt does not hold.
Exit 2 on usage errors, and without cargo, rustc, or cargo-about at its pinned version (the
message names the install command). The hand entries are checked first, without cargo.
"""

import html
import html.parser
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import tomllib
from pathlib import Path

import attribution

CARGO_ABOUT_VERSION = "0.9.3"
INSTALL = f"cargo install --locked --features cli cargo-about@{CARGO_ABOUT_VERSION}"
ROOT = Path(__file__).resolve().parents[2]
LICENSES = ROOT / "scripts" / "licenses"
TEXTS = LICENSES / "texts"
MANIFEST = ROOT / "crates" / "voxstrata-wasm" / "Cargo.toml"
PACKAGE = ROOT / "wasm" / "js" / "package.json"
TARGET = "wasm32-wasip1"
CORE_TARGET = "wasm32-unknown-unknown"
RELEASES = "https://github.com/matthiaskoenig/voxstrata/releases/download"
# The licenses of the package's own files: voxstrata's LICENSE and the cell model of live/.
OWN = {"MIT", "CC-BY-SA-4.0"}
USAGE = (
    "usage: scripts/licenses/notices.sh <out file> | --check | --cargo-about-version"
    " | --vendor-rust-notices"
)
# The notices of the Rust standard library, vendored byte for byte from the documentation of the
# toolchain of rust-toolchain.toml (share/doc/rust of its sysroot, the component rustc):
# COPYRIGHT-library.html (its in-tree files and its out-of-tree crates, each with its notices
# verbatim), which the notice holds as text (html_text), and the license texts of licenses/ which
# its in-tree files name. <text file>: <file of share/doc/rust>.
RUST_NOTICES = {
    "Rust-COPYRIGHT-library.html": "COPYRIGHT-library.html",
    "Rust-licenses-Apache-2.0.txt": "licenses/Apache-2.0.txt",
    "Rust-licenses-MIT.txt": "licenses/MIT.txt",
    "Rust-licenses-Unicode-3.0.txt": "licenses/Unicode-3.0.txt",
    "Rust-licenses-LLVM-exception.txt": "licenses/LLVM-exception.txt",
    "Rust-licenses-BSD-2-Clause.txt": "licenses/BSD-2-Clause.txt",
}
RULE = "-" * 79
WIDTH = 99


class Failed(Exception):
    """A failed check (exit 1)."""


class Unusable(Exception):
    """A usage error or a missing tool (exit 2)."""


def wrap(text: str) -> str:
    return textwrap.fill(
        text, width=WIDTH, break_long_words=False, break_on_hyphens=False
    )


def sources_url(version: str) -> str:
    return f"{RELEASES}/v{version}/voxstrata-sources-{version}.tar"


def terms(expression: str) -> list[str]:
    """The license terms of an SPDX expression, `<id> WITH <exception>` one term."""
    flat = expression.replace("(", " ").replace(")", " ")
    return [t.strip() for t in re.split(r"\s+(?:AND|OR)\s+", flat.strip()) if t.strip()]


def pin_value(pin: str, root: Path = ROOT) -> str:
    """The value of a pin `<file>:<key>`: KEY=value of a file of such lines, or a dotted key of a
    TOML file (a path relative to `root`)."""
    file, sep, key = pin.partition(":")
    if not sep or not key:
        raise Failed(f"pin {pin!r} is not <file>:<key>")
    path = root / file
    if not path.is_file():
        raise Failed(f"pin {pin}: {file} does not exist")
    if path.suffix == ".toml":
        value = tomllib.loads(path.read_text())
        for part in key.split("."):
            if not isinstance(value, dict) or part not in value:
                raise Failed(f"pin {pin}: {file} has no {key}")
            value = value[part]
        return str(value)
    match = re.search(rf"^{re.escape(key)}=(.*)$", path.read_text(), re.MULTILINE)
    if match is None:
        raise Failed(f"pin {pin}: {file} has no {key}")
    return match.group(1).strip()


def hand_entries() -> list[dict]:
    """The hand entries, each checked against its pin, for its texts and its `uses`."""
    entries = tomllib.loads((LICENSES / "hand-entries.toml").read_text())["entry"]
    keys = ("name", "version", "pin", "license", "uses", "source", "texts", "about")
    errors = []
    for entry in entries:
        name = entry.get("name", "?")
        missing = [key for key in keys if key not in entry]
        if missing:
            errors.append(f"hand entry {name}: no {', '.join(missing)}")
            continue
        try:
            pinned = pin_value(entry["pin"])
        except Failed as error:
            errors.append(f"hand entry {name}: {error}")
        else:
            if pinned != entry["version"]:
                errors.append(
                    f"hand entry {name}: version {entry['version']}, but its pin "
                    f"{entry['pin']} is {pinned}"
                )
        for text in entry["texts"]:
            if not (TEXTS / text).is_file():
                errors.append(
                    f"hand entry {name}: its text {text} is missing from scripts/licenses/texts"
                )
        for term in entry["uses"]:
            if term not in terms(entry["license"]):
                errors.append(
                    f"hand entry {name}: it uses {term}, no term of {entry['license']}"
                )
    if errors:
        raise Failed("\n".join(errors))
    return entries


def need_cargo_about() -> None:
    if shutil.which("cargo") is None:
        raise Unusable("no cargo on PATH: install Rust (rustup)")
    if shutil.which("cargo-about") is None:
        raise Unusable(f"no cargo-about on PATH; install it: {INSTALL}")
    have = subprocess.run(
        ["cargo-about", "--version"], capture_output=True, text=True, check=False
    ).stdout.split()
    if have[-1:] != [CARGO_ABOUT_VERSION]:
        raise Unusable(
            f"cargo-about {' '.join(have[1:]) or '(unknown version)'} on PATH, not the pinned "
            f"{CARGO_ABOUT_VERSION}; install it: {INSTALL}"
        )


# The tags of a block of text in COPYRIGHT-library.html.
HTML_BLOCKS = frozenset(
    {
        "p",
        "div",
        "h1",
        "h2",
        "h3",
        "li",
        "ul",
        "details",
        "summary",
        "pre",
        "title",
    }
)


class _Text(html.parser.HTMLParser):
    """HTML to plain text: the text of <pre> verbatim, every other run of text one paragraph
    (wrapped), a <summary> as `--- <file> ---` before the text it opens."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.blocks: list[str] = []
        self.words: list[str] = []
        self.pre: list[str] | None = None
        self.skip = 0

    def flush(self) -> None:
        text = " ".join(" ".join(self.words).split())
        self.words = []
        if text:
            self.blocks.append(wrap(text))

    def handle_starttag(self, tag, attrs):
        if tag in ("head", "style", "script"):
            self.skip += 1
        elif tag == "pre":
            self.flush()
            self.pre = []
        elif tag in HTML_BLOCKS:
            self.flush()

    def handle_endtag(self, tag):
        if tag in ("head", "style", "script"):
            self.skip -= 1
        elif tag == "pre" and self.pre is not None:
            self.blocks.append("".join(self.pre).strip("\n"))
            self.pre = None
        elif tag == "summary":
            text = " ".join(" ".join(self.words).split())
            self.words = []
            self.blocks.append(f"--- {text} ---")
        elif tag in HTML_BLOCKS:
            self.flush()

    def handle_data(self, data):
        if self.skip:
            return
        if self.pre is not None:
            self.pre.append(data)
        else:
            self.words.append(data)


def html_text(source: str) -> str:
    """The text of an HTML document of notices (COPYRIGHT-library.html), the same every time."""
    parser = _Text()
    parser.feed(source)
    parser.close()
    parser.flush()
    return "\n\n".join(block for block in parser.blocks if block.strip()) + "\n"


def rust_doc() -> Path:
    """share/doc/rust of the toolchain of rust-toolchain.toml."""
    try:
        result = subprocess.run(
            ["rustc", "--print", "sysroot"],
            cwd=ROOT,
            capture_output=True,
            text=True,
            check=False,
        )
    except FileNotFoundError:
        raise Unusable("no rustc on PATH: install Rust (rustup)") from None
    if result.returncode != 0:
        raise Failed(f"{result.stderr.rstrip()}\nrustc --print sysroot failed")
    return Path(result.stdout.strip()) / "share" / "doc" / "rust"


def rust_notices() -> dict[str, bytes]:
    """The files RUST_NOTICES vendors, as they are in the toolchain of rust-toolchain.toml."""
    doc = rust_doc()
    files = {}
    for name, source in RUST_NOTICES.items():
        path = doc / source
        if not path.is_file():
            raise Failed(
                f"{path}: missing, the notices of the Rust standard library of the toolchain "
                f"{pin_value('rust-toolchain.toml:toolchain.channel')} (its component rustc)"
            )
        files[name] = path.read_bytes()
    return files


def check_rust_notices() -> None:
    """The vendored notices of the Rust standard library are those of the toolchain of
    rust-toolchain.toml, byte for byte: a new toolchain needs them vendored again."""
    stale = [
        name
        for name, content in rust_notices().items()
        if not (TEXTS / name).is_file() or (TEXTS / name).read_bytes() != content
    ]
    if stale:
        raise Failed(
            f"scripts/licenses/texts/{', '.join(stale)}: not the notices of the Rust toolchain "
            f"{pin_value('rust-toolchain.toml:toolchain.channel')} of rust-toolchain.toml; "
            "vendor them again: scripts/licenses/notices.sh --vendor-rust-notices"
        )


def cargo(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["cargo", *args], cwd=ROOT, capture_output=True, text=True, check=False
    )


def fetch(manifest: Path) -> None:
    """The packages of the lock of `manifest`'s workspace in cargo's cache, for every target:
    cargo-about runs `cargo metadata --frozen`, which needs the packages of every platform, not
    only those of the module's target. With CARGO_NET_OFFLINE=true from the cache alone."""
    result = cargo("fetch", "--locked", "--manifest-path", str(manifest))
    if result.returncode != 0:
        raise Failed(f"{result.stderr.rstrip()}\ncargo fetch of {manifest} failed")


def metadata(manifest: Path, target: str) -> dict:
    result = cargo(
        "metadata", "--format-version", "1", "--locked", "--offline",
        "--manifest-path", str(manifest), "--filter-platform", target,
    )  # fmt: skip
    if result.returncode != 0:
        raise Failed(f"{result.stderr.rstrip()}\ncargo metadata of {manifest} failed")
    return json.loads(result.stdout)


def sbmlsim_core() -> tuple[Path, str]:
    """The checkout of sbmlsim-core the wasm build's crates come from, and its revision, which
    must be SBMLSIM_CORE_KERNEL_REV (compiler.wasm and mathlib.wasm are built from it) and whose
    Rust toolchain must be ours (part 2 names our standard library)."""
    packages = metadata(MANIFEST, TARGET)["packages"]
    abi = next((p for p in packages if p["name"] == "sbmlsim-abi"), None)
    if abi is None or "#" not in (abi.get("source") or ""):
        raise Failed("crates/voxstrata-wasm has no sbmlsim-abi of a git checkout")
    rev = abi["source"].rsplit("#", 1)[1]
    pinned = pin_value("deps/versions.env:SBMLSIM_CORE_KERNEL_REV")
    if rev != pinned:
        raise Failed(
            f"the sbmlsim-core of crates/voxstrata-wasm/Cargo.lock is {rev}, but "
            f"SBMLSIM_CORE_KERNEL_REV (the revision of compiler.wasm and mathlib.wasm) is {pinned}"
        )
    root = Path(abi["manifest_path"]).parents[2]
    ours = pin_value("rust-toolchain.toml:toolchain.channel")
    theirs = pin_value("rust-toolchain.toml:toolchain.channel", root)
    if theirs != ours:
        raise Failed(
            f"sbmlsim-core's toolchain is {theirs}, ours {ours}: part 2 names the standard "
            "library of ours only"
        )
    return root, rev


def failed_crates(stderr: str, manifest: Path, target: str) -> list[str]:
    """The crates whose manifests cargo-about's diagnostics point to, as `name version`."""
    paths = set(re.findall(r"┌─ (\S+/Cargo\.toml)", stderr))
    if not paths:
        return []
    try:
        packages = metadata(manifest, target)["packages"]
    except Failed:
        return sorted(paths)
    found = {
        p["manifest_path"]: f"{p['name']} {p['version']} ({p.get('license')})"
        for p in packages
        if p["manifest_path"] in paths
    }
    return sorted(found.get(path, path) for path in paths)


def about(manifest: Path, target: str, *args: str) -> str:
    """cargo-about's output for the crates of `manifest` on `target`, offline: JSON
    (`--format json`) or the rendering of about.hbs."""
    with tempfile.TemporaryDirectory() as tmp:
        config = Path(tmp) / "about.toml"
        config.write_text(
            (ROOT / "about.toml").read_text().replace("@TEXTS@", str(TEXTS))
        )
        out = Path(tmp) / "out"
        result = cargo(
            "about", "--color", "never", "generate", "--frozen", "-c", str(config),
            "-m", str(manifest), "--target", target, *args, "-o", str(out),
        )  # fmt: skip
        if result.returncode != 0:
            crates = failed_crates(result.stderr, manifest, target)
            named = (
                "crates outside the allowed licenses of about.toml (or without a license "
                f"expression cargo-about can meet): {', '.join(crates)}\n"
                if crates
                else ""
            )
            raise Failed(f"{result.stderr.rstrip()}\n{named}cargo-about failed")
        return out.read_text()


# sbmlsim-core's engine and what links it: the C library SUNDIALS (BSD-3-Clause) in
# sbmlsim-csolvers. No module holds it (the optional feature `native` of sbmlsim-fit and
# sbmlsim-petab pulls it in), so the notice has no hand entry for it. The port of AMD of
# SuiteSparse to Rust (sbmlsim-sparse-lu, since sbmlsim-core 0.88.0) is a crate, whose notice is
# in the crate parts (about.toml).
ENGINE = ("sbmlsim-csolvers", "sbmlsim-host", "sbmlsim-batch")


def check_engine(listing: dict, module: str) -> None:
    """Fails when the crates of `module` hold sbmlsim-core's engine: its C library would then
    be in the module without an entry of the notice."""
    found = sorted(
        f"{c['package']['name']} {c['package']['version']}"
        for c in listing["crates"]
        if c["package"]["name"] in ENGINE
    )
    if found:
        raise Failed(
            f"the crates of {module} hold {', '.join(found)}, sbmlsim-core's engine (SUNDIALS, "
            "a C library under BSD-3-Clause): the notice has no entry for it "
            "(scripts/licenses/hand-entries.toml)"
        )


def check_crates(listing: dict) -> int:
    """Checks cargo-about's JSON: every crate has its own license texts, every clarification and
    workaround applies. Returns the number of crates."""
    config = tomllib.loads((ROOT / "about.toml").read_text())
    clarified = {
        name
        for name, value in config.items()
        if isinstance(value, dict) and "clarify" in value
    } | set(config.get("workarounds", []))
    crates = {
        (c["package"]["name"], c["package"]["version"]) for c in listing["crates"]
    }
    texts: dict[tuple[str, str], list[str | None]] = {crate: [] for crate in crates}
    for license in listing["licenses"]:
        for used in license["used_by"]:
            crate = (used["crate"]["name"], used["crate"]["version"])
            texts.setdefault(crate, []).append(license["source_path"])
    # A clarification's text: a path relative to the crate, or one of scripts/licenses/texts. A
    # scan's text is an absolute path into the crate's package.
    vendored = f"{TEXTS}{os.sep}"
    errors = []
    for (name, version), paths in sorted(texts.items()):
        if not paths:
            errors.append(f"{name} {version}: no license text")
        elif None in paths:
            errors.append(
                f"{name} {version}: no license file of its own (cargo-about's canonical text); "
                "clarify it in about.toml"
            )
        elif name in clarified and any(
            Path(p).is_absolute() and not p.startswith(vendored) for p in paths
        ):
            errors.append(
                f"{name} {version}: its clarification in about.toml does not apply (a changed "
                "file or a new version): cargo-about scanned the crate instead"
            )
    if errors:
        raise Failed("\n".join(errors))
    return len(crates)


def package_licenses() -> list[str]:
    """The terms of the `license` of wasm/js/package.json, which must be a plain AND."""
    expression = json.loads(PACKAGE.read_text())["license"]
    parts = [t.strip() for t in expression.split(" AND ")]
    if any(" OR " in t or "(" in t or ")" in t for t in parts):
        raise Failed(
            f"the license of wasm/js/package.json, {expression}, is not a plain AND of licenses"
        )
    return parts


def check_package(names: set[str]) -> None:
    """The `license` of the package is an AND of exactly the licenses the notice names."""
    field = set(package_licenses())
    missing, extra = sorted(names - field), sorted(field - names)
    if missing or extra:
        raise Failed(
            "the license of wasm/js/package.json is not the licenses of the notice: "
            + "; ".join(
                part
                for part in (
                    f"it lacks {', '.join(missing)}" if missing else "",
                    f"it names {', '.join(extra)}, which the notice does not"
                    if extra
                    else "",
                )
                if part
            )
        )


def expression(names: set[str]) -> str:
    return " AND ".join(sorted(names, key=lambda name: (name != "MIT", name)))


def text_of(name: str) -> str:
    """A text of scripts/licenses/texts as the notice holds it: an HTML one as plain text."""
    content = (TEXTS / name).read_text()
    return html_text(content) if name.endswith(".html") else content


def hand_part(entries: list[dict]) -> str:
    parts = [
        "2. The C libraries and the runtime of voxstrata.wasm",
        "=" * 79,
        "",
        wrap(
            "What voxstrata.wasm links statically besides the crates of part 1, and the runtime "
            "its toolchain compiles into it, each with its version (the pins of the build: "
            "deps/versions.env, rust-toolchain.toml), its license expression, its source and its "
            "license texts."
        ),
    ]
    for entry in entries:
        parts += [
            "",
            RULE,
            f"{entry['name']} {entry['version']}: {entry['license']}",
            f"Source: {entry['source']}",
            RULE,
            "",
            wrap(entry["about"]),
        ]
        for text in entry["texts"]:
            parts += ["", f"--- {text} ---", "", text_of(text).rstrip("\n")]
    return "\n".join(parts) + "\n"


def crates_part(heading: str, rule: str, intro: str, rendering: str) -> str:
    return f"{heading}\n{rule * 79}\n\n{wrap(intro)}\n\n{rendering.strip(chr(10))}\n"


PART1 = (
    "The crates of crates/voxstrata-wasm/Cargo.lock as cargo resolves them for wasm32-wasip1 with "
    "the features of the build (procedural macros among them, which run in the compiler), each "
    "with its license expression, as cargo-about (about.toml) finds them. Where an expression "
    "offers a choice, the first of MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, "
    "BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0, MPL-2.0, CC0-1.0 and BSL-1.0 which meets "
    "it is used."
)
PART3 = (
    "compiler.wasm and mathlib.wasm in sbmlsim-core/ are built by scripts/wasm/build.sh from "
    "sbmlsim-core at SBMLSIM_CORE_KERNEL_REV ({rev}), as sbmlsim-core's crates/host/build.rs "
    "builds them: compiler.wasm from the crate sbmlsim-wasm with its default features, "
    "mathlib.wasm from the crate sbmlsim-mathlib, both for wasm32-unknown-unknown with the Rust "
    "toolchain of part 2, whose standard library is in both. Neither links a C library. Below "
    "the crates of each as cargo resolves them for wasm32-unknown-unknown, with their license "
    "expressions and texts as cargo-about finds them, with the allowed set and the preference "
    "of part 1."
)


def main(argv: list[str]) -> int:
    options = ("--check", "--cargo-about-version", "--vendor-rust-notices")
    if (
        len(argv) != 1
        or not argv[0]
        or (argv[0].startswith("-") and argv[0] not in options)
    ):
        raise Unusable(USAGE)
    if argv[0] == "--cargo-about-version":
        print(CARGO_ABOUT_VERSION)
        return 0
    if argv[0] == "--vendor-rust-notices":
        for name, content in rust_notices().items():
            (TEXTS / name).write_bytes(content)
            print(f"scripts/licenses/texts/{name}")
        return 0
    entries = hand_entries()
    try:
        preamble = attribution.render((LICENSES / "preamble.txt").read_text())
    except attribution.Unknown as error:
        raise Failed(f"scripts/licenses/preamble.txt: {error}") from None
    package_licenses()
    need_cargo_about()
    check_rust_notices()
    names = set(OWN) | {term for entry in entries for term in entry["uses"]}
    counts = {}

    def crates_of(module: str, manifest: Path, target: str) -> None:
        listing = json.loads(about(manifest, target, "--format", "json"))
        check_engine(listing, module)
        counts[module] = check_crates(listing)
        names.update(license["id"] for license in listing["licenses"])

    # voxstrata.wasm first: its crates name the checkout of sbmlsim-core of the other two.
    fetch(MANIFEST)
    crates_of("voxstrata.wasm", MANIFEST, TARGET)
    core, rev = sbmlsim_core()
    fetch(core / "Cargo.toml")
    graphs = {
        "voxstrata.wasm": (MANIFEST, TARGET),
        "compiler.wasm": (core / "crates" / "wasm" / "Cargo.toml", CORE_TARGET),
        "mathlib.wasm": (core / "crates" / "mathlib" / "Cargo.toml", CORE_TARGET),
    }
    for module in ("compiler.wasm", "mathlib.wasm"):
        crates_of(module, *graphs[module])
    check_package(names)
    summary = ", ".join(f"{module} {count} crates" for module, count in counts.items())
    summary += f", {len(entries)} hand entries, the licenses {expression(names)}"
    if argv[0] == "--check":
        print(f"notices: {summary}: ok")
        return 0
    version = json.loads(PACKAGE.read_text())["version"]
    hbs = str(ROOT / "about.hbs")
    render = {module: about(m, t, hbs) for module, (m, t) in graphs.items()}
    preamble = preamble.rstrip("\n").replace("@LICENSES@", wrap(expression(names)))
    text = "\n\n\n".join(
        [
            preamble,
            crates_part(
                "1. The Rust crates of voxstrata.wasm",
                "=",
                PART1,
                render["voxstrata.wasm"],
            ).rstrip("\n"),
            hand_part(entries).rstrip("\n"),
            crates_part(
                "3. The Rust crates of sbmlsim-core's compiler.wasm and mathlib.wasm",
                "=",
                PART3.format(rev=rev),
                "",
            ).rstrip("\n"),
            crates_part(
                "3.1. compiler.wasm",
                "-",
                "The crates of sbmlsim-wasm (sbmlsim-core's crates/wasm).",
                render["compiler.wasm"],
            ).rstrip("\n"),
            crates_part(
                "3.2. mathlib.wasm",
                "-",
                "The crates of sbmlsim-mathlib (sbmlsim-core's crates/mathlib).",
                render["mathlib.wasm"],
            ).rstrip("\n"),
        ]
    )
    text = text.replace("\r\n", "\n") + "\n"
    text = text.replace("@SOURCES_URL@", sources_url(version))
    text = text.replace("@SBMLSIM_CORE_REV@", rev).replace("@VERSION@", version)
    out = Path(argv[0])
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(f".{out.name}.{os.getpid()}")
    tmp.write_text(text)
    tmp.replace(out)
    print(f"notices: {summary}: {out}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except Failed as error:
        print(f"{error}\nnotices: failed", file=sys.stderr)
        sys.exit(1)
    except Unusable as error:
        print(error, file=sys.stderr)
        sys.exit(2)

#!/usr/bin/env python3
"""The third-party notice of @voxstrata/wasm, LICENSE-THIRD-PARTY (scripts/licenses/notices.sh).

Usage:
  notices.sh <out file>              writes the notice
  notices.sh --check                 the checks of the notice, without writing it
  notices.sh --cargo-about-version   prints the pinned version of cargo-about (CI installs it)

The notice is part 1, cargo-about's rendering (about.hbs, about.toml) of the crates of
crates/voxstrata-wasm/Cargo.lock linked for wasm32-wasip1 with the default features (those of
scripts/wasm/build.sh), with the preamble of about.hbs, then part 2, the hand entries of
scripts/licenses/hand-entries.toml in their order, each with its texts of scripts/licenses/texts
verbatim. @VERSION@ is the version of wasm/js/package.json and @SOURCES_URL@ the URL of the
release's sources asset (scripts/release/sources.sh). The same tree gives the same bytes.

Exit 1, naming what fails, when:
- a hand entry's version is not the value of its pin, or one of its texts is missing;
- a crate's license falls outside the allowed set (`accepted` of about.toml);
- a crate has no license text, or takes cargo-about's canonical text for want of its own;
- a clarification of about.toml (or a workaround) no longer applies, so that cargo-about would
  fall back to its scan of the crate (a changed file, a new version).
Exit 2 on usage errors, and without cargo, or cargo-about at its pinned version (the message
names the install command). The hand entries are checked first, without cargo.
"""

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

CARGO_ABOUT_VERSION = "0.9.3"
INSTALL = f"cargo install --locked --features cli cargo-about@{CARGO_ABOUT_VERSION}"
ROOT = Path(__file__).resolve().parents[2]
LICENSES = ROOT / "scripts" / "licenses"
TEXTS = LICENSES / "texts"
MANIFEST = ROOT / "crates" / "voxstrata-wasm" / "Cargo.toml"
TARGET = "wasm32-wasip1"
RELEASES = "https://github.com/matthiaskoenig/voxstrata/releases/download"
USAGE = (
    "usage: scripts/licenses/notices.sh <out file> | --check | --cargo-about-version"
)
RULE = "-" * 79


class Failed(Exception):
    """A failed check (exit 1)."""


class Unusable(Exception):
    """A usage error or a missing tool (exit 2)."""


def sources_url(version: str) -> str:
    return f"{RELEASES}/v{version}/voxstrata-sources-{version}.tar"


def package_version() -> str:
    return json.loads((ROOT / "wasm" / "js" / "package.json").read_text())["version"]


def pin_value(pin: str) -> str:
    """The value of a pin `<file>:<key>`: KEY=value of a file of such lines, or a dotted key of a
    TOML file (a path relative to the repository)."""
    file, sep, key = pin.partition(":")
    if not sep or not key:
        raise Failed(f"pin {pin!r} is not <file>:<key>")
    path = ROOT / file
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
    """The hand entries, each checked against its pin and for its texts."""
    entries = tomllib.loads((LICENSES / "hand-entries.toml").read_text())["entry"]
    errors = []
    for entry in entries:
        name = entry.get("name", "?")
        missing = [
            key
            for key in ("name", "version", "pin", "license", "source", "texts", "about")
            if key not in entry
        ]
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


def cargo(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["cargo", *args], cwd=ROOT, capture_output=True, text=True, check=False
    )


def failed_crates(stderr: str) -> list[str]:
    """The crates whose manifests cargo-about's diagnostics point to, as `name version`."""
    paths = set(re.findall(r"┌─ (\S+/Cargo\.toml)", stderr))
    if not paths:
        return []
    metadata = cargo(
        "metadata", "--format-version", "1", "--locked", "--offline",
        "--manifest-path", str(MANIFEST), "--filter-platform", TARGET,
    )  # fmt: skip
    if metadata.returncode != 0:
        return sorted(paths)
    found = {}
    for package in json.loads(metadata.stdout)["packages"]:
        if package["manifest_path"] in paths:
            found[package["manifest_path"]] = (
                f"{package['name']} {package['version']} ({package.get('license')})"
            )
    return sorted(found.get(path, path) for path in paths)


def about(*args: str) -> str:
    """cargo-about's output for the crates of the wasm build: JSON (`--format json`) or the
    rendering of about.hbs."""
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "out"
        result = cargo(
            "about", "--color", "never", "generate", "--locked",
            "-c", str(ROOT / "about.toml"), "-m", str(MANIFEST),
            *args, "-o", str(out),
        )  # fmt: skip
        if result.returncode != 0:
            crates = failed_crates(result.stderr)
            named = (
                "crates outside the allowed licenses of about.toml (or without a license "
                f"expression cargo-about can meet): {', '.join(crates)}\n"
                if crates
                else ""
            )
            raise Failed(f"{result.stderr.rstrip()}\n{named}cargo-about failed")
        return out.read_text()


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
    errors = []
    for (name, version), paths in sorted(texts.items()):
        if not paths:
            errors.append(f"{name} {version}: no license text")
        elif None in paths:
            errors.append(
                f"{name} {version}: no license file of its own (cargo-about's canonical text); "
                "clarify it in about.toml"
            )
        elif name in clarified and any(Path(p).is_absolute() for p in paths):
            errors.append(
                f"{name} {version}: its clarification in about.toml does not apply (a changed "
                "file or a new version): cargo-about scanned the crate instead"
            )
    if errors:
        raise Failed("\n".join(errors))
    return len(crates)


def hand_part(entries: list[dict]) -> str:
    parts = [
        "2. The C libraries and the runtime of voxstrata.wasm",
        "=" * 79,
        "",
        textwrap.fill(
            "What voxstrata.wasm links statically besides the crates of part 1, and the runtime "
            "its toolchain compiles into it, each with its version (the pins of the build: "
            "deps/versions.env, rust-toolchain.toml), its license expression, its source and its "
            "license texts.",
            width=99,
            break_on_hyphens=False,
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
            textwrap.fill(
                entry["about"], width=99, break_long_words=False, break_on_hyphens=False
            ),
        ]
        for text in entry["texts"]:
            parts += [
                "",
                f"--- {text} ---",
                "",
                (TEXTS / text).read_text().rstrip("\n"),
            ]
    return "\n".join(parts) + "\n"


def notice(entries: list[dict]) -> str:
    version = package_version()
    crates = about(str(ROOT / "about.hbs"))
    text = crates.rstrip("\n") + "\n\n\n" + hand_part(entries)
    text = text.replace("\r\n", "\n").replace("@SOURCES_URL@", sources_url(version))
    return text.replace("@VERSION@", version)


def main(argv: list[str]) -> int:
    options = ("--check", "--cargo-about-version")
    if (
        len(argv) != 1
        or not argv[0]
        or (argv[0].startswith("-") and argv[0] not in options)
    ):
        raise Unusable(USAGE)
    if argv[0] == "--cargo-about-version":
        print(CARGO_ABOUT_VERSION)
        return 0
    entries = hand_entries()
    need_cargo_about()
    fetch = cargo(
        "fetch", "--locked", "--manifest-path", str(MANIFEST), "--target", TARGET
    )
    if fetch.returncode != 0:
        raise Failed(f"{fetch.stderr.rstrip()}\ncargo fetch failed")
    count = check_crates(json.loads(about("--format", "json")))
    if argv[0] == "--check":
        print(f"notices: {count} crates and {len(entries)} hand entries: ok")
        return 0
    out = Path(argv[0])
    text = notice(entries)
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(f".{out.name}.{os.getpid()}")
    tmp.write_text(text)
    tmp.replace(out)
    print(f"notices: {count} crates and {len(entries)} hand entries: {out}")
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

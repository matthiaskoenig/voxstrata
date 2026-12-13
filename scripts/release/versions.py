#!/usr/bin/env python3
"""The one version of voxstrata: the workspace, the browser build and the npm packages.

Usage:
  versions.py [--root DIR] check <tag>     exit 0 if <tag> is v plus the version of every file
                                           below and every member crate inherits the workspace's
                                           version; else 1, naming each file which disagrees
  versions.py [--root DIR] set <version>   writes <version> into every file below
  versions.py [--root DIR] version         prints the workspace's version ([workspace.package]
                                           of Cargo.toml)
  versions.py npm-tag <version>            prints the npm dist-tag: next for a prerelease,
                                           latest otherwise

The files: Cargo.toml ([workspace.package] version, inherited by every crate of crates/ through
version.workspace = true), crates/voxstrata-wasm/Cargo.toml and wasm/host/Cargo.toml (workspaces
of their own), wasm/js/package.json and crates/contracts/npm/package.json. `check` also holds the
npm locks wasm/js/package-lock.json and crates/contracts/npm/package-lock.json to the tag (their
`version` and `packages[""].version`), which `set` leaves alone: `npm install --package-lock-only
--ignore-scripts` writes them from their package.json, as scripts/release/cut.sh does after `set`.
A version is X.Y.Z or X.Y.Z-rc.N; anything else is refused (exit 1). --root is the repository
(default: the one holding this script). The release workflow runs `check` on its tag (a dry run
of it, `check` of v plus `version`), and scripts/release/cut.sh runs `set`.
"""

import argparse
import json
import re
import sys
import tomllib
from pathlib import Path

VERSION = re.compile(r"^\d+\.\d+\.\d+(-rc\.\d+)?$")

# (path, TOML section or None for a package.json, required)
FILES = [
    ("Cargo.toml", "workspace.package", True),
    ("crates/voxstrata-wasm/Cargo.toml", "package", True),
    ("wasm/host/Cargo.toml", "package", True),
    ("wasm/js/package.json", None, True),
    ("crates/contracts/npm/package.json", None, True),
]

# The npm locks of the package.json files above: `check` only (npm writes them).
LOCKS = ["wasm/js/package-lock.json", "crates/contracts/npm/package-lock.json"]

# The version line of a package.json: the top-level key, indented by two spaces.
JSON_VERSION = re.compile(r'^(  "version": ")([^"]*)(")', re.MULTILINE)
TOML_VERSION = re.compile(r'^(version\s*=\s*")([^"]*)(")\s*$', re.MULTILINE)


class Refused(Exception):
    pass


def valid(version: str) -> str:
    if not VERSION.match(version):
        raise Refused(f"{version!r} is not a version (X.Y.Z or X.Y.Z-rc.N)")
    return version


def section_span(text: str, section: str) -> tuple[int, int]:
    """The span of a TOML table: from its header to the next header or the end (empty if none)."""
    header = re.search(rf"^\[{re.escape(section)}\]\s*$", text, re.MULTILINE)
    if header is None:
        return 0, 0
    following = re.compile(r"^\[", re.MULTILINE).search(text, header.end())
    return header.end(), following.start() if following else len(text)


def parse(text: str, section: str | None) -> str | None:
    if section is None:
        value = json.loads(text).get("version")
    else:
        value = tomllib.loads(text)
        for key in section.split("."):
            value = value.get(key, {})
        value = value.get("version")
    return value if isinstance(value, str) else None


def read(path: Path, section: str | None) -> str | None:
    return parse(path.read_text(), section)


def rewrite(rel: str, path: Path, section: str | None, version: str) -> str:
    """The text of the file with its version line set to version, nothing else changed."""
    text = path.read_text()
    if section is None:
        start, end, pattern = 0, len(text), JSON_VERSION
    else:
        (start, end), pattern = section_span(text, section), TOML_VERSION
    match = pattern.search(text, start, end)
    if match is None:
        raise Refused(
            f"{rel}: no version line" + (f" in [{section}]" if section else "")
        )
    text = text[: match.start(2)] + version + text[match.end(2) :]
    if parse(text, section) != version:
        raise Refused(f"{rel}: the version did not take")
    return text


def files(root: Path):
    for rel, section, required in FILES:
        path = root / rel
        if path.exists():
            yield rel, path, section
        elif required:
            raise Refused(f"{rel}: missing")


def member_crates(root: Path):
    """The crates of crates/ which are members of the workspace and do not inherit its version."""
    for manifest in sorted(root.glob("crates/*/Cargo.toml")):
        data = tomllib.loads(manifest.read_text())
        if "workspace" in data:  # a workspace of its own, such as voxstrata-wasm
            continue
        version = data.get("package", {}).get("version")
        if version != {"workspace": True}:
            yield manifest.relative_to(root).as_posix(), version


def lock_versions(root: Path):
    """(lock, field, version) of each npm lock: its `version` and `packages[""].version`."""
    for rel in LOCKS:
        path = root / rel
        if not path.exists():
            raise Refused(f"{rel}: missing")
        data = json.loads(path.read_text())
        yield rel, "version", data.get("version")
        yield (
            rel,
            'packages[""].version',
            data.get("packages", {}).get("", {}).get("version"),
        )


def check(root: Path, tag: str) -> int:
    if not tag.startswith("v"):
        raise Refused(f"the tag {tag!r} does not start with v")
    want = valid(tag[1:])
    wrong = 0
    for rel, path, section in files(root):
        found = read(path, section)
        if found != want:
            print(f"{rel}: version {found}, the tag {tag} says {want}", file=sys.stderr)
            wrong += 1
    for rel, field, found in lock_versions(root):
        if found != want:
            print(
                f"{rel}: {field} {found}, the tag {tag} says {want}; npm writes it: npm install "
                f"--prefix {Path(rel).parent.as_posix()} --package-lock-only --ignore-scripts",
                file=sys.stderr,
            )
            wrong += 1
    for rel, version in member_crates(root):
        print(
            f"{rel}: version {version!r}, not version.workspace = true", file=sys.stderr
        )
        wrong += 1
    return 1 if wrong else 0


def set_version(root: Path, version: str) -> int:
    valid(version)
    # Every file is rewritten in memory first: a file without a version line changes none.
    texts = [
        (rel, path, rewrite(rel, path, section, version))
        for rel, path, section in files(root)
    ]
    for rel, path, text in texts:
        path.write_text(text)
        print(f"{rel}: {version}")
    return 0


def workspace_version(root: Path) -> int:
    rel, section, _ = FILES[0]
    version = read(root / rel, section)
    if version is None:
        raise Refused(f"{rel}: no version in [{section}]")
    print(version)
    return 0


def npm_tag(version: str) -> int:
    print("next" if "-" in valid(version) else "latest")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--root", type=Path, default=Path(__file__).resolve().parents[2]
    )
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check").add_argument("tag")
    commands.add_parser("set").add_argument("version")
    commands.add_parser("version")
    commands.add_parser("npm-tag").add_argument("version")
    args = parser.parse_args(argv)
    try:
        if args.command == "check":
            return check(args.root, args.tag)
        if args.command == "set":
            return set_version(args.root, args.version)
        if args.command == "version":
            return workspace_version(args.root)
        return npm_tag(args.version)
    except Refused as refusal:
        print(f"versions.py: {refusal}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

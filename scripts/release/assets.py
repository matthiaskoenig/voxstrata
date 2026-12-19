#!/usr/bin/env python3
"""Checks the built assets of a release against its version and commit.

Usage:
  assets.py check <version> <commit> <dir>

<dir> holds what the release publishes of a build: voxstrata-contract-<version>.tgz,
voxstrata-wasm-<version>.tgz and voxstrata-showcase-<version>.tar. It exits 0 when

- each package's package.json names its package (@voxstrata/contract, @voxstrata/wasm) and the
  version;
- the golden stores of @voxstrata/contract (golden/manifest.json) are of that version and name the
  commit (its first 12 hex digits), as scripts/contract/golden.sh writes them with
  VOXSTRATA_REQUIRE_COMMIT=1;
- the build record of @voxstrata/wasm (artifacts.env) names the version and the commit (its first
  12 hex digits), as scripts/contract/pack-wasm.sh writes it with VOXSTRATA_REQUIRE_COMMIT=1;
- the showcase's manifest.json (scripts/release/showcase.sh) names the version and the commit;

and otherwise 1, naming each mismatch. Usage errors exit 2. The release workflow
(.github/workflows/release.yml, job release) runs it on the artifacts of the CI run of the tag's
commit, or on those it built itself, before it puts them on the release.
"""

import io
import json
import re
import sys
import tarfile
from pathlib import Path

VERSION = re.compile(r"^\d+\.\d+\.\d+(-rc\.\d+)?$")
COMMIT = re.compile(r"^[0-9a-f]{40}$")


def member(archive, name):
    """The bytes of the member name of a tar (gzip or not), or None."""
    with tarfile.open(archive) as tar:
        try:
            file = tar.extractfile(name)
        except KeyError:
            return None
        return file.read() if file is not None else None


def env_file(data):
    values = {}
    for line in data.decode().splitlines():
        line = line.strip()
        if line and not line.startswith("#") and "=" in line:
            key, value = line.split("=", 1)
            values[key] = value
    return values


def check(version, commit, root):
    errors = []
    short = commit[:12]

    def expect(what, found, wanted):
        if found != wanted:
            errors.append(f"{what} is {found!r}, not {wanted!r}")

    for name, package in [
        ("contract", "@voxstrata/contract"),
        ("wasm", "@voxstrata/wasm"),
    ]:
        tgz = root / f"voxstrata-{name}-{version}.tgz"
        if not tgz.is_file():
            errors.append(f"{tgz.name}: missing")
            continue
        data = member(tgz, "package/package.json")
        if data is None:
            errors.append(f"{tgz.name}: no package/package.json")
            continue
        meta = json.loads(data)
        expect(f"{tgz.name}: the name of package.json", meta.get("name"), package)
        expect(f"{tgz.name}: the version of package.json", meta.get("version"), version)
        if name == "contract":
            data = member(tgz, "package/golden/manifest.json")
            if data is None:
                errors.append(f"{tgz.name}: no package/golden/manifest.json")
                continue
            golden = json.loads(data)
            expect(
                f"{tgz.name}: the version of the golden stores",
                golden.get("voxstrata"),
                version,
            )
            expect(
                f"{tgz.name}: the commit of the golden stores",
                golden.get("commit"),
                short,
            )
        else:
            data = member(tgz, "package/artifacts.env")
            if data is None:
                errors.append(f"{tgz.name}: no package/artifacts.env")
                continue
            record = env_file(data)
            expect(
                f"{tgz.name}: VOXSTRATA_VERSION",
                record.get("VOXSTRATA_VERSION"),
                version,
            )
            expect(
                f"{tgz.name}: VOXSTRATA_COMMIT", record.get("VOXSTRATA_COMMIT"), short
            )

    showcase = root / f"voxstrata-showcase-{version}.tar"
    if not showcase.is_file():
        errors.append(f"{showcase.name}: missing")
    else:
        data = member(showcase, "manifest.json")
        if data is None:
            errors.append(f"{showcase.name}: no manifest.json")
        else:
            manifest = json.load(io.BytesIO(data))
            expect(
                f"{showcase.name}: the version of manifest.json",
                manifest.get("voxstrata"),
                version,
            )
            expect(
                f"{showcase.name}: the commit of manifest.json",
                manifest.get("commit"),
                commit,
            )
    return errors


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) != 4 or argv[0] != "check":
        print("usage: assets.py check <version> <commit> <dir>", file=sys.stderr)
        return 2
    _, version, commit, root = argv
    if not VERSION.match(version):
        print(
            f"assets.py: {version}: not a version X.Y.Z or X.Y.Z-rc.N", file=sys.stderr
        )
        return 2
    if not COMMIT.match(commit):
        print(f"assets.py: {commit}: not a commit (40 hex digits)", file=sys.stderr)
        return 2
    root = Path(root)
    if not root.is_dir():
        print(f"assets.py: {root}: not a directory", file=sys.stderr)
        return 2
    errors = check(version, commit, root)
    for error in errors:
        print(f"assets.py: {error}", file=sys.stderr)
    if errors:
        return 1
    print(f"the assets of {version} name {version} and the commit {commit[:12]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

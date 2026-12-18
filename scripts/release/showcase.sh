#!/usr/bin/env bash
# The showcase of a release, <out dir>/voxstrata-showcase-<version>.tar (.github/workflows/
# showcase.yml, the job showcase of ci.yml): the stores of the cheap example studies, each result.zarr of
# <runs dir>/<name> as <name>.result.zarr.tar (as the example prereleases hold theirs), for the
# names lobule-2d, lobule-3d and voxel-bile-1000um, and beside them:
#
# - manifest.json: the version, the commit, the license files, and per store its file, size,
#   sha256, study, format (the version of the root attributes of result.zarr, or `contract`
#   under their key voxstrata) and what of its study changed;
# - LICENSE: voxstrata's MIT license, that of manifest.json;
# - LICENSE-DATA (scripts/release/showcase-LICENSE-DATA.in through
#   scripts/licenses/attribution.py): the stores' CC BY-SA 4.0, with the attribution of the models
#   they are simulated with (scripts/licenses/models.txt).
#
# Every tar is deterministic: its entries sorted by name (bytewise), mtime 0, uid and gid 0, the
# modes normalized (a+rX, u+w, go-w).
#
# Usage: scripts/release/showcase.sh <version> <commit> <runs dir> <out dir>
#   <version>: X.Y.Z or X.Y.Z-rc.N; <commit>: the release's commit (40 hex digits).
# It prints the archive's path last. Usage errors and a missing store exit 2.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
USAGE="usage: scripts/release/showcase.sh <version> <commit> <runs dir> <out dir>"
[[ $# -eq 4 ]] || { echo "$USAGE" >&2; exit 2; }
VERSION="$1"
COMMIT="$2"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] ||
  { echo "$VERSION: not a version X.Y.Z or X.Y.Z-rc.N" >&2; echo "$USAGE" >&2; exit 2; }
[[ "$COMMIT" =~ ^[0-9a-f]{40}$ ]] ||
  { echo "$COMMIT: not a commit (40 hex digits)" >&2; echo "$USAGE" >&2; exit 2; }
RUNS="$(realpath -m "$3")"
OUT="$(realpath -m "$4")"
NAMES=(lobule-2d lobule-3d voxel-bile-1000um)
for name in "${NAMES[@]}"; do
  [[ -f "$RUNS/$name/result.zarr/zarr.json" ]] ||
    { echo "$RUNS/$name/result.zarr: missing (no store of the run $name)" >&2; exit 2; }
done
TAR=(tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner "--mode=a+rX,u+w,go-w"
  --format=gnu)

PACK="$(mktemp -d "${TMPDIR:-/tmp}/showcase.XXXXXXXX")"
trap 'rm -rf "$PACK"' EXIT
for name in "${NAMES[@]}"; do
  "${TAR[@]}" -cf "$PACK/$name.result.zarr.tar" -C "$RUNS/$name" result.zarr
done
cp "$ROOT/LICENSE" "$PACK/LICENSE"
python3 "$ROOT/scripts/licenses/attribution.py" "$ROOT/scripts/release/showcase-LICENSE-DATA.in" \
  "$PACK/LICENSE-DATA"
python3 - "$RUNS" "$PACK" "$VERSION" "$COMMIT" <<'PY'
import hashlib, json, pathlib, sys

runs, pack = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
version, commit = sys.argv[3], sys.argv[4]
studies = {
    "lobule-2d": ("testdata/studies/lobules/viewer_example.study.json", None),
    "lobule-3d": ("testdata/studies/lobules3d/viewer_example.study.json", None),
    "voxel-bile-1000um": (
        "testdata/studies/voxels/vessels_10_ged_trees_bile.study.json",
        "voxel_um 1000, its first 600 s (showcase.yml, Run the voxel example)",
    ),
}
stores = []
for name, (study, changed) in studies.items():
    root = json.loads((runs / name / "result.zarr" / "zarr.json").read_text())
    attributes = root["attributes"]
    fmt = attributes["voxstrata"]["contract"] if "voxstrata" in attributes else attributes["version"]
    file = pack / f"{name}.result.zarr.tar"
    store = {"name": name, "study": study, "format": fmt, "file": file.name,
             "bytes": file.stat().st_size,
             "sha256": hashlib.sha256(file.read_bytes()).hexdigest()}
    if changed:
        store["changed"] = changed
    stores.append(store)
manifest = {
    "voxstrata": version,
    "commit": commit,
    "licenses": {
        "stores": {"license": "CC-BY-SA-4.0", "file": "LICENSE-DATA"},
        "manifest.json": {"license": "MIT", "file": "LICENSE"},
    },
    "stores": stores,
}
(pack / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
PY
cat "$PACK/manifest.json"
mkdir -p "$OUT"
archive="$OUT/voxstrata-showcase-$VERSION.tar"
mapfile -t entries < <(cd "$PACK" && printf '%s\n' * | LC_ALL=C sort)
"${TAR[@]}" -cf "$archive.part" -C "$PACK" "${entries[@]}"
mv "$archive.part" "$archive"
echo "voxstrata-showcase-$VERSION.tar: $(wc -c <"$archive") bytes"
echo "$archive"

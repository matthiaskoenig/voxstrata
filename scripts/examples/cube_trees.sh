#!/usr/bin/env bash
# The five cube vascular trees of the viewer's examples (matthiaskoenig/voxstrata-viewer): the
# vessel sets Cube_quad_10, _100, _1000, _10000 and _100000 of the lab's Julia tree generator
# (four trees each, A, B, P and V), imported by `voxstrata import` as `geometry/1` stores and
# packed as the assets of a GitHub release which the viewer's site downloads. A new store means a
# new release and new pins in showcase.lock.json of the viewer, both made by a maintainer with
# what this script prints. The stores also serve locally: `voxstrata serve <out dir>`.
#
# Usage: [CUBE_TREES=/data/koeniglab/vascular_trees/julia] scripts/examples/cube_trees.sh <out dir>
#
# 1. refuses a dirty working tree, a missing $CUBE_TREES/Cube_quad_<n> and an existing
#    <out dir>/cube-quad-<n> (a store is never overwritten), then builds the release voxstrata
#    (native dependencies of deps/install/native-opt, else native-check, else built as `opt`);
# 2. per n in 10 100 1000 10000 100000: writes <out dir>/models/cube_quad_<n>.model.json from
#    testdata/models/cube_quad_10.model.json (the id and the absolute path of the set), imports it
#    into <out dir>/cube-quad-<n>/geometry.zarr and checks the store with
#    scripts/examples/check_cube_tree.py (4 trees of 2n + 1 edges, 4n + 4 terminals with their
#    design flows, the commit of the build, not dirty);
# 3. packs each store into <out dir>/cube-quad-<n>-<short sha>.geometry.zarr.tar, a tar which is
#    the same bytes for the same store (names sorted, mtime 2026-12-02 00:00Z, owner and group 0,
#    modes rw-rw-r-- and rwxrwxr-x), writes <out dir>/cube-trees-<short sha>.notes.md, and prints
#    the release command and the five entries of the viewer's showcase.lock.json to pin.
#
# The commit is the one checked out, which must be clean: the stores name it. The sets are read
# only and the stores keep their absolute paths (the importer records them). Needs jq, a Rust
# toolchain and tar. The sets are on a network share: a run takes a minute or so.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
USAGE="usage: scripts/examples/cube_trees.sh <out dir>"
OUT="$(realpath -m "${1:?$USAGE}")"
CUBE_TREES="${CUBE_TREES:-/data/koeniglab/vascular_trees/julia}"
SIZES=(10 100 1000 10000 100000)
TEMPLATE=testdata/models/cube_quad_10.model.json
REPO=matthiaskoenig/voxstrata

cd "$ROOT"
[[ -z "$(git status --porcelain)" ]] ||
  { echo "the working tree is not clean: the stores name the commit checked out" >&2; exit 2; }
for n in "${SIZES[@]}"; do
  [[ -d "$CUBE_TREES/Cube_quad_$n" ]] ||
    { echo "$CUBE_TREES/Cube_quad_$n is missing: set CUBE_TREES to the vessel sets" >&2; exit 2; }
  [[ ! -e "$OUT/cube-quad-$n" ]] ||
    { echo "$OUT/cube-quad-$n exists: another <out dir>, or remove it" >&2; exit 2; }
done
sha="$(git rev-parse HEAD)"
short="$(git rev-parse --short=7 HEAD)"
mkdir -p "$OUT/models"

echo "== build ($short)"
for env in native-opt native-check; do
  [[ -f deps/install/$env/env.sh ]] && break
done
[[ -f deps/install/$env/env.sh ]] || { scripts/deps/build-native.sh opt; env=native-opt; }
# shellcheck source=/dev/null
. "deps/install/$env/env.sh"
cargo build --quiet --release --locked -p voxstrata
BIN="${CARGO_TARGET_DIR:-$ROOT/target}/release/voxstrata"

tars=()
entries=()
lines=()
for n in "${SIZES[@]}"; do
  echo "== cube_quad_$n"
  model="$OUT/models/cube_quad_$n.model.json"
  jq --arg id "cube_quad_$n" --arg path "$CUBE_TREES/Cube_quad_$n" \
    '.id = $id | .sources[0].path = $path' "$TEMPLATE" > "$model"
  "$BIN" import "$model" --out "$OUT/cube-quad-$n/geometry.zarr"
  python3 scripts/examples/check_cube_tree.py "$OUT/cube-quad-$n/geometry.zarr" \
    --terminals "$n" --commit "$sha"
  name="cube-quad-$n-$short"
  tar="$OUT/$name.geometry.zarr.tar"
  LC_ALL=C tar --sort=name --mtime='2026-12-02 00:00Z' --owner=0 --group=0 --numeric-owner \
    --mode=ug=rwX,o=rX -cf "$tar" -C "$OUT/cube-quad-$n" geometry.zarr
  bytes="$(stat -c %s "$tar")"
  sum="$(sha256sum "$tar" | cut -d' ' -f1)"
  echo "$tar: $bytes bytes, sha256 $sum"
  tars+=("$tar")
  lines+=("\`$name.geometry.zarr.tar\`: $bytes bytes, sha256 \`$sum\`")
  entries+=("{\"page\": \"trees\", \"name\": \"cube-quad-$n\", \"url\": \"https://github.com/$REPO/releases/download/example-cube-trees-$short/$name.geometry.zarr.tar\", \"sha256\": \"$sum\", \"format\": \"geometry/1\"}")
done

NOTES="$OUT/cube-trees-$short.notes.md"
{
  echo "The cube vascular trees of the viewer's examples (matthiaskoenig/voxstrata-viewer), data"
  echo "only: the sets Cube_quad_<n> of the lab's Julia tree generator (n = ${SIZES[*]}), four trees"
  echo "each (A, B, P and V), as \`geometry/1\` stores of \`voxstrata import\` at commit $sha,"
  echo "packed by \`scripts/examples/cube_trees.sh\`:"
  echo
  echo "    voxstrata import <model> --out <dir>/geometry.zarr"
  echo
  echo "The stores keep the absolute source paths the importer records"
  echo "(\`$CUBE_TREES/Cube_quad_<n>\`)."
  echo
  printf -- '- %s\n' "${lines[@]}"
  echo
  echo "Licence of the stores: Creative Commons Attribution-ShareAlike 4.0 International (CC BY-SA"
  echo "4.0, https://creativecommons.org/licenses/by-sa/4.0/), as scripts/release/showcase-LICENSE-DATA.in"
  echo "states it for the stores of the showcase. Material derived from them must be shared under CC"
  echo "BY-SA 4.0 with this attribution."
} > "$NOTES"

printf -v notes_q '%q' "$NOTES"
tars_q=""
for tar in "${tars[@]}"; do printf -v q '%q' "$tar"; tars_q+="$q "; done
echo
echo "== release (a maintainer)"
echo "gh release create example-cube-trees-$short ${tars_q}--repo $REPO --target $sha --prerelease \\"
echo "  --title 'Example stores: cube vascular trees ($short)' --notes-file $notes_q"
echo
echo "== the pins in showcase.lock.json of the viewer (matthiaskoenig/voxstrata-viewer)"
printf '%s\n' "${entries[@]}"
echo
echo "== view them locally"
echo "voxstrata serve $OUT"

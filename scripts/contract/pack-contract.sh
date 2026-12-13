#!/usr/bin/env bash
# Packs @voxstrata/contract: the package of crates/contracts/npm with the JSON schemas of
# schemas/, the golden stores of scripts/contract/golden.sh and the types built from the schemas
# (crates/contracts/npm/build.mjs), as <out dir>/voxstrata-contract-<version>.tgz.
#
# Usage: scripts/contract/pack-contract.sh <golden dir> <out dir>
#
# In a temporary copy of crates/contracts/npm (the source tree stays as it is) it:
# 1. stages schemas/ (schemas/*.schema.json), golden/ (<golden dir> whole, with its manifest.json),
#    LICENSE, and LICENSE-DATA from its template LICENSE-DATA.in with the models' attribution of
#    scripts/licenses/models.txt (scripts/licenses/attribution.py), and installs the locked dev
#    dependencies (`npm ci --prefer-offline`: npm's cache first, the registry for what it lacks);
# 2. builds dist/ (`node build.mjs schemas dist`);
# 3. checks with Node that every format of the manifest is one of the package's FORMATS, and that
#    the manifest's voxstrata version is the package's (exit 1 naming what differs);
# 4. writes test/golden.generated.ts, the attributes of golden stores as object literals typed
#    VoxelResultMeta (voxel-vessels), ResultMeta and RunInfo (fem-2d-lobule's root and run
#    record), and compiles the type test test/types.test-d.ts, which imports it, against the
#    staged package (`tsc --noEmit`);
# 5. packs it (`npm pack --pack-destination <out dir>`) and fails if the tarball is over
#    20,000,000 bytes (it is then removed).
# It prints the tarball's path last. Usage errors exit 2, a failed check (3 to 5) exits 1.
# The temporary copy is made under TMPDIR (default /tmp): on a machine whose /tmp is small, set it
# elsewhere (on the workstation of this project, under /datam2/tmp).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
USAGE="usage: scripts/contract/pack-contract.sh <golden dir> <out dir>"
[[ $# -eq 2 ]] || { echo "$USAGE" >&2; exit 2; }
[[ -f "$1/manifest.json" ]] ||
  { echo "$1: no manifest.json (scripts/contract/golden.sh writes it)" >&2; exit 2; }
GOLDEN="$(realpath "$1")"
OUT="$(realpath -m "$2")"
NPM_DIR="$ROOT/crates/contracts/npm"
MAX_BYTES=20000000
for tool in node npm; do
  command -v "$tool" >/dev/null || { echo "no $tool: install Node (>= 22)" >&2; exit 2; }
done

STAGE="$(mktemp -d "${TMPDIR:-/tmp}/pack-contract.XXXXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
PKG="$STAGE/package"
mkdir "$PKG"

echo "==> staging $PKG"
tar -C "$NPM_DIR" --exclude=./node_modules --exclude=./dist --exclude=./schemas \
  --exclude=./golden -cf - . | tar -C "$PKG" -xf -
mkdir "$PKG/schemas"
cp "$ROOT"/schemas/*.schema.json "$PKG/schemas/"
cp -R "$GOLDEN" "$PKG/golden"
cp "$ROOT/LICENSE" "$PKG/LICENSE"
python3 "$ROOT/scripts/licenses/attribution.py" "$PKG/LICENSE-DATA.in" "$PKG/LICENSE-DATA"
rm "$PKG/LICENSE-DATA.in"
(cd "$PKG" && npm ci --prefer-offline --ignore-scripts --no-audit --no-fund --loglevel=error)

echo "==> types"
node "$PKG/build.mjs" "$PKG/schemas" "$PKG/dist"

echo "==> formats of the golden stores"
node --input-type=module - "$PKG" <<'JS'
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const pkg = process.argv[2];
const { FORMATS } = await import(pathToFileURL(path.join(pkg, 'dist', 'index.js')).href);
const manifest = JSON.parse(readFileSync(path.join(pkg, 'golden', 'manifest.json'), 'utf8'));
const { version } = JSON.parse(readFileSync(path.join(pkg, 'package.json'), 'utf8'));
let wrong = 0;
for (const format of manifest.formats ?? []) {
  if (!FORMATS.includes(format)) {
    console.error(`manifest.json: the format ${format} is not in FORMATS (${FORMATS.join(', ')})`);
    wrong += 1;
  }
}
if (manifest.voxstrata !== version) {
  console.error(`manifest.json: voxstrata ${manifest.voxstrata}, the package ${version}`);
  wrong += 1;
}
if (wrong > 0) process.exit(1);
console.log(`formats ${manifest.formats.join(', ')}: all in FORMATS`);
JS

echo "==> type test"
# TypeScript widens the strings of an imported JSON file and checks excess keys only on an object
# literal, so the type test also gets the golden stores' attributes as literals: the voxel
# store's root (VoxelResultMeta), and the root (ResultMeta) and the run record (RunInfo) of a
# store of the finite elements.
node --input-type=module - "$PKG" <<'JS'
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const pkg = process.argv[2];
// [the exported name, its type, the group's zarr.json under golden/, the key of its attributes]
const literals = [
  ['voxelVesselsMeta', 'VoxelResultMeta', 'voxel-vessels/result.zarr/zarr.json', 'voxstrata'],
  ['fem2dLobuleMeta', 'ResultMeta', 'fem-2d-lobule/result.zarr/zarr.json', null],
  ['fem2dLobuleRun', 'RunInfo', 'fem-2d-lobule/result.zarr/run/zarr.json', null],
];
const types = [...new Set(literals.map((l) => l[1]))].sort().join(', ');
const lines = [
  '// written by scripts/contract/pack-contract.sh from the golden stores',
  `import type { ${types} } from '@voxstrata/contract';`,
];
for (const [name, type, rel, key] of literals) {
  const file = path.join(pkg, 'golden', rel);
  if (!existsSync(file)) {
    console.error(`golden/${rel}: missing (a case of testdata/golden/cases.json)`);
    process.exit(1);
  }
  const attributes = JSON.parse(readFileSync(file, 'utf8')).attributes;
  const value = key === null ? attributes : attributes?.[key];
  if (value === undefined) {
    console.error(`golden/${rel}: no attributes${key === null ? '' : `.${key}`}`);
    process.exit(1);
  }
  lines.push('', `// golden/${rel}, attributes${key === null ? '' : `.${key}`}`);
  lines.push(`export const ${name}: ${type} = ${JSON.stringify(value, null, 2)};`);
}
writeFileSync(path.join(pkg, 'test', 'golden.generated.ts'), `${lines.join('\n')}\n`);
JS
(cd "$PKG" && node_modules/.bin/tsc --noEmit -p tsconfig.json) ||
  { echo "the type test failed (test/types.test-d.ts)" >&2; exit 1; }

echo "==> pack"
mkdir -p "$OUT"
name="$(cd "$PKG" && npm pack --ignore-scripts --pack-destination "$OUT" --loglevel=error |
  tail -1)"
tarball="$OUT/$name"
[[ -f "$tarball" ]] || { echo "npm pack wrote no $tarball" >&2; exit 1; }
bytes="$(wc -c <"$tarball")"
if [[ $bytes -gt $MAX_BYTES ]]; then
  rm -f "$tarball"
  echo "$name: $bytes bytes, over $MAX_BYTES (20 MB); removed" >&2
  exit 1
fi
echo "$name: $bytes bytes"
echo "$tarball"

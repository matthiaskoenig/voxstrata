#!/usr/bin/env bash
# Packs @voxstrata/wasm: the package of wasm/js with the browser build of scripts/wasm/build.sh
# and the inputs of the live runs, as <out dir>/voxstrata-wasm-<version>.tgz.
#
# Usage: scripts/contract/pack-wasm.sh <out dir>
#
# Needs the build of scripts/wasm/build.sh (without --browser, which writes no artifacts.env):
# target/wasm/artifacts.env names voxstrata.wasm and sbmlsim-core's compiler.wasm and
# mathlib.wasm, and wasm/js/sbmlsim-core/ holds sbmlsim-core's compile.mjs and kernel.mjs; and the
# third-party notice target/wasm/LICENSE-THIRD-PARTY (scripts/licenses/notices.sh, which
# scripts/contract/build.sh runs before this). In a temporary directory (the source tree stays as
# it is) it:
# 1. checks that sbmlsim-core's modules and JavaScript are of SBMLSIM_CORE_KERNEL_REV
#    (deps/versions.env), else the build is stale (exit 1), and with VOXSTRATA_REQUIRE_COMMIT=1
#    (the release workflow) that the tree is a git checkout with a commit, else it refuses the
#    commit `unknown` (exit 1);
# 2. stages voxstrata.mjs, voxstrata.d.ts, pool.mjs, kernel-worker.mjs, package.json, README.md,
#    LICENSE, the notice LICENSE-THIRD-PARTY with GPL-3.0.txt and LGPL-3.0.txt (of
#    scripts/licenses/texts; Mmg's license), voxstrata.wasm, sbmlsim-core/ (compile.mjs, kernel.mjs,
#    compiler.wasm, mathlib.wasm), live/ (the slabs testdata/studies/lobules3d/slab_h75.scene.json
#    and slab.scene.json, the demo's study testdata/studies/live/demo.study.json and its cell model
#    testdata/models/spt_liver_cell.xml, and live/hcc/ with live/hcc/exclusive/: the study, scene,
#    SBML and composition of testdata/studies/hcc_browser and hcc_browser_exclusive) and
#    artifacts.env, the build record: the version, the commit (12 hex digits, `unknown` outside a
#    git checkout), sbmlsim-core's revision and the paths of the three modules relative to the package; a notice which does not name the URL of
#    the sources asset of the package's version is stale (exit 1);
# 3. installs the locked dev dependencies (`npm ci --prefer-offline`: npm's cache first, the
#    registry for what it lacks) and type checks voxstrata.d.ts (`tsc`), and
#    checks that every file the exports name is in the package;
# 4. packs it (`npm pack --pack-destination <out dir>`) and fails if the tarball is over
#    20,000,000 bytes (it is then removed).
# It prints the tarball's path last. Usage errors and a missing build exit 2, a failed check exits
# 1. The temporary directory is made under TMPDIR (default /tmp): on a machine whose /tmp is
# small, set it elsewhere (on the workstation of this project, under /datam2/tmp).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
USAGE="usage: scripts/contract/pack-wasm.sh <out dir>"
[[ $# -eq 1 ]] || { echo "$USAGE" >&2; exit 2; }
OUT="$(realpath -m "$1")"
JS_DIR="$ROOT/wasm/js"
BUILD_ENV="$ROOT/target/wasm/artifacts.env"
NOTICE="$ROOT/target/wasm/LICENSE-THIRD-PARTY"
TEXTS="$ROOT/scripts/licenses/texts"
MAX_BYTES=20000000
# shellcheck source=SCRIPTDIR/../../deps/versions.env
. "$ROOT/deps/versions.env"
for tool in node npm; do
  command -v "$tool" >/dev/null || { echo "no $tool: install Node (>= 22)" >&2; exit 2; }
done

# The paths of the build's artifacts.env.
[[ -f "$BUILD_ENV" ]] ||
  { echo "$BUILD_ENV: missing; run scripts/wasm/build.sh (without --browser)" >&2; exit 2; }
build_path() {
  local value
  value="$(sed -n "s/^$1=//p" "$BUILD_ENV" | tail -1)"
  [[ -n "$value" ]] || { echo "$BUILD_ENV has no $1; run scripts/wasm/build.sh" >&2; exit 2; }
  echo "$value"
}
VOXSTRATA_WASM="$(build_path VOXSTRATA_WASM)"
SBMLSIM_COMPILER="$(build_path SBMLSIM_COMPILER)"
SBMLSIM_MATHLIB="$(build_path SBMLSIM_MATHLIB)"
# <path in the package>:<source>
INPUTS=(
  "voxstrata.wasm:$VOXSTRATA_WASM"
  "sbmlsim-core/compile.mjs:$JS_DIR/sbmlsim-core/compile.mjs"
  "sbmlsim-core/kernel.mjs:$JS_DIR/sbmlsim-core/kernel.mjs"
  "sbmlsim-core/compiler.wasm:$SBMLSIM_COMPILER"
  "sbmlsim-core/mathlib.wasm:$SBMLSIM_MATHLIB"
  "live/slab_h75.scene.json:$ROOT/testdata/studies/lobules3d/slab_h75.scene.json"
  "live/slab.scene.json:$ROOT/testdata/studies/lobules3d/slab.scene.json"
  "live/demo.study.json:$ROOT/testdata/studies/live/demo.study.json"
  "live/spt_liver_cell.xml:$ROOT/testdata/models/spt_liver_cell.xml"
  # The HCC study of the HCC demo, which Voxstrata Studio's web application runs from these
  # files (matthiaskoenig/voxstrata-studio, its link's scene=hcc):
  # the continuous model in live/hcc/ and the exclusive one in live/hcc/exclusive/, each with
  # its study, its scene, its SBML and its composition.
  "live/hcc/4nM.study.json:$ROOT/testdata/studies/hcc_browser/4nM.study.json"
  "live/hcc/scene.json:$ROOT/testdata/studies/hcc_browser/scene.json"
  "live/hcc/hcc_lenvatinib.xml:$ROOT/testdata/studies/hcc_browser/hcc_lenvatinib.xml"
  "live/hcc/composition.json:$ROOT/testdata/studies/hcc_browser/composition.json"
  "live/hcc/exclusive/4nM.study.json:$ROOT/testdata/studies/hcc_browser_exclusive/4nM.study.json"
  "live/hcc/exclusive/scene.json:$ROOT/testdata/studies/hcc_browser_exclusive/scene.json"
  "live/hcc/exclusive/hcc_exclusive.xml:$ROOT/testdata/studies/hcc_browser_exclusive/hcc_exclusive.xml"
  "live/hcc/exclusive/composition.json:$ROOT/testdata/studies/hcc_browser_exclusive/composition.json"
)
for entry in "${INPUTS[@]}"; do
  [[ -f "${entry#*:}" ]] || { echo "${entry#*:}: missing; run scripts/wasm/build.sh" >&2; exit 2; }
done
[[ -f "$NOTICE" ]] || {
  echo "$NOTICE: missing; run scripts/licenses/notices.sh target/wasm/LICENSE-THIRD-PARTY" >&2
  exit 2
}

echo "==> sbmlsim-core at $SBMLSIM_CORE_KERNEL_REV"
stale=0
for rev in "$JS_DIR/sbmlsim-core/REV" "$(dirname "$SBMLSIM_COMPILER")/REV"; do
  have="$(cat "$rev" 2>/dev/null || echo none)"
  if [[ "$have" != "$SBMLSIM_CORE_KERNEL_REV" ]]; then
    echo "$rev: $have, not SBMLSIM_CORE_KERNEL_REV $SBMLSIM_CORE_KERNEL_REV" >&2
    stale=1
  fi
done
[[ $stale == 0 ]] || { echo "the build is stale: run scripts/wasm/build.sh" >&2; exit 1; }
commit="$(git -C "$ROOT" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)"
if [[ "${VOXSTRATA_REQUIRE_COMMIT:-}" == 1 && ! "$commit" =~ ^[0-9a-f]{12}$ ]]; then
  echo "the commit is unknown ($ROOT is no git checkout with a commit), and" \
    "VOXSTRATA_REQUIRE_COMMIT=1 requires one: pack in a git checkout" >&2
  exit 1
fi

STAGE="$(mktemp -d "${TMPDIR:-/tmp}/pack-wasm.XXXXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
PKG="$STAGE/package"
mkdir -p "$PKG/sbmlsim-core" "$PKG/live/hcc/exclusive"

echo "==> staging $PKG"
for file in voxstrata.mjs voxstrata.d.ts pool.mjs kernel-worker.mjs package.json \
  package-lock.json tsconfig.json README.md; do
  cp "$JS_DIR/$file" "$PKG/$file"
done
cp "$ROOT/LICENSE" "$PKG/LICENSE"
cp "$NOTICE" "$PKG/LICENSE-THIRD-PARTY"
cp "$TEXTS/GPL-3.0.txt" "$TEXTS/LGPL-3.0.txt" "$PKG/"
for entry in "${INPUTS[@]}"; do
  cp "${entry#*:}" "$PKG/${entry%%:*}"
  chmod 644 "$PKG/${entry%%:*}"
done
version="$(node -p "require(process.argv[1]).version" "$PKG/package.json")"
sources="https://github.com/matthiaskoenig/voxstrata/releases/download/v$version/voxstrata-sources-$version.tar"
grep -qF "$sources" "$PKG/LICENSE-THIRD-PARTY" || {
  echo "$NOTICE does not name $sources: it is stale; run scripts/licenses/notices.sh" \
    "target/wasm/LICENSE-THIRD-PARTY" >&2
  exit 1
}
cat >"$PKG/artifacts.env" <<EOF
# Written by scripts/contract/pack-wasm.sh: the build record of @voxstrata/wasm, its paths
# relative to the package.
VOXSTRATA_VERSION=$version
VOXSTRATA_COMMIT=$commit
SBMLSIM_CORE_REV=$SBMLSIM_CORE_KERNEL_REV
VOXSTRATA_WASM=voxstrata.wasm
SBMLSIM_COMPILER=sbmlsim-core/compiler.wasm
SBMLSIM_MATHLIB=sbmlsim-core/mathlib.wasm
EOF
(cd "$PKG" && npm ci --prefer-offline --ignore-scripts --no-audit --no-fund --loglevel=error)

echo "==> type check"
(cd "$PKG" && node_modules/.bin/tsc --noEmit -p tsconfig.json) ||
  { echo "the type check of voxstrata.d.ts failed" >&2; exit 1; }

echo "==> exports"
node --input-type=module - "$PKG" <<'JS'
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

const pkg = process.argv[2];
const { exports } = JSON.parse(readFileSync(path.join(pkg, 'package.json'), 'utf8'));
const targets = Object.values(exports).flatMap((t) => (typeof t === 'string' ? [t] : Object.values(t)));
let missing = 0;
for (const target of targets) {
  const file = path.join(pkg, target.replace(/\*$/, ''));
  const there = target.endsWith('*') ? existsSync(file) && readdirSync(file).length > 0 : existsSync(file);
  if (!there) {
    console.error(`package.json exports ${target}, which the package does not hold`);
    missing += 1;
  }
}
if (missing > 0) process.exit(1);
console.log(`${targets.length} export targets: all in the package`);
JS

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

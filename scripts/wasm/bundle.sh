#!/usr/bin/env bash
# Assembles the lobule and HCC live pages with the browser build into a static site:
# <site>/demo/lobule/ and <site>/demo/hcc/.
#
# - the page of docs/demo/lobule (index.html), its simulation worker worker.mjs and its service
#   worker coi.js, which makes the page cross-origin isolated;
# - the viewer, built here (`npm run build --prefix viewer`), in viewer/: the page is the viewer
#   in live mode, `<voxstrata-viewer live="./">`, and worker.mjs writes the run's store with its
#   viewer/voxstrata-live-store.js;
# - the JavaScript glue voxstrata.mjs of @voxstrata/wasm (viewer/node_modules/@voxstrata/wasm) with
#   its kernel pool (pool.mjs, kernel-worker.mjs) and sbmlsim-core's compile.mjs and kernel.mjs in
#   sbmlsim-core/;
# - voxstrata.wasm, sbmlsim-core's compiler.wasm and mathlib.wasm, of the same package;
# - the SBML of the SPT cell model (live/spt_liver_cell.xml of the package);
#
# and the colour scheme and styles the page loads from the viewer's folder of the site,
# docs/viewer/page.js and docs/viewer/page.css, in <site>/viewer/, and the viewer's icons,
# docs/assets/brand/voxstrata-viewer, in <site>/assets/brand/voxstrata-viewer/, as the site's
# build puts them there.
#
# Usage: scripts/wasm/bundle.sh <site dir>
# Needs: the viewer's packages (npm ci --prefix viewer), @voxstrata/wasm among them. The docs
# workflow bundles into a folder of its own and adds its demo/lobule to the site after the site is
# built; locally a folder under target/ is ignored by git. No process it starts outlives it
# (scripts/lib/proc.sh): the end-to-end tests run it with a time limit.
# shellcheck source=scripts/lib/proc.sh
source "$(dirname "${BASH_SOURCE[0]}")/../lib/proc.sh"
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SITE="${1:?usage: scripts/wasm/bundle.sh <site dir>}"
OUT="$SITE/demo/lobule"
[[ -d "$ROOT/viewer/node_modules" ]] ||
  { echo "no viewer/node_modules: run npm ci --prefix viewer" >&2; exit 2; }
PKG="$ROOT/viewer/node_modules/@voxstrata/wasm"
files=(
  "$PKG/voxstrata.wasm"
  "$PKG/voxstrata.mjs"
  "$PKG/sbmlsim-core/compiler.wasm"
  "$PKG/sbmlsim-core/mathlib.wasm"
  "$PKG/sbmlsim-core/compile.mjs"
  "$PKG/sbmlsim-core/kernel.mjs"
  "$PKG/live/spt_liver_cell.xml"
  "$PKG/live/hcc/exclusive/scene.json"
)
for file in "${files[@]}"; do
  [[ -f "$file" ]] || { echo "no $file: run npm ci --prefix viewer" >&2; exit 2; }
done

# in the background, waited for: a signal reaches the traps of proc.sh at once, which end the
# build's processes too
npm run build --prefix "$ROOT/viewer" --silent >/dev/null &
wait "$!"
mkdir -p "$OUT/sbmlsim-core" "$SITE/viewer"
rm -rf "$OUT/viewer"
cp -R "$ROOT/viewer/dist" "$OUT/viewer"
cp "$ROOT"/docs/demo/lobule/{index.html,worker.mjs,coi.js} "$OUT/"
cp "$PKG"/{voxstrata.mjs,pool.mjs,kernel-worker.mjs,voxstrata.wasm} "$OUT/"
cp "$PKG/sbmlsim-core/compile.mjs" "$PKG/sbmlsim-core/kernel.mjs" "$OUT/sbmlsim-core/"
cp "$PKG/sbmlsim-core/compiler.wasm" "$PKG/sbmlsim-core/mathlib.wasm" "$OUT/"
cp "$PKG/live/spt_liver_cell.xml" "$OUT/"
# The voxel example uses the same WASM build and SBML compiler. Its inputs are pinned generated
# fixtures from voxstrata-models; the controls change a copy, never the source model.
HCC="$SITE/demo/hcc"
mkdir -p "$HCC/sbmlsim-core"
rm -rf "$HCC/viewer"
cp -R "$ROOT/viewer/dist" "$HCC/viewer"
cp "$ROOT/docs/demo/hcc/index.html" "$HCC/"
cp "$ROOT/docs/demo/lobule/coi.js" "$HCC/"
cp "$PKG"/{voxstrata.mjs,pool.mjs,kernel-worker.mjs,voxstrata.wasm} "$HCC/"
cp "$PKG/sbmlsim-core/compile.mjs" "$PKG/sbmlsim-core/kernel.mjs" "$HCC/sbmlsim-core/"
cp "$PKG/sbmlsim-core/compiler.wasm" "$PKG/sbmlsim-core/mathlib.wasm" "$HCC/"
cp "$PKG"/live/hcc/{scene.json,4nM.study.json,hcc_lenvatinib.xml,composition.json} "$HCC/"
mkdir -p "$HCC/exclusive"
cp "$PKG"/live/hcc/exclusive/{scene.json,4nM.study.json,hcc_exclusive.xml,composition.json} \
  "$HCC/exclusive/"
cp "$ROOT/docs/viewer/page.js" "$ROOT/docs/viewer/page.css" "$SITE/viewer/"
mkdir -p "$SITE/assets/brand"
rm -rf "$SITE/assets/brand/voxstrata-viewer"
cp -R "$ROOT/docs/assets/brand/voxstrata-viewer" "$SITE/assets/brand/"
echo "the lobule demo in $OUT ($(du -sh "$OUT" | cut -f1))"
echo "the HCC demo in $HCC ($(du -sh "$HCC" | cut -f1))"

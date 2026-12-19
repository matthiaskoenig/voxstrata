#!/usr/bin/env bash
# The contract packages of a build of voxstrata, @voxstrata/contract and @voxstrata/wasm, as CI's
# job contract (.github/workflows/packages.yml, also the release's) and the full scripts/check.sh
# make them (docs/contracts.md, The packages):
#
# 1. schemas/ is current: `cargo run -p contracts --example write-schemas`, then no difference of
#    schemas/ from git's index (a stale schema fails, and so does a new one git does not track);
# 2. the golden stores of the given voxstrata (scripts/contract/golden.sh) in <out dir>/golden;
# 3. the golden stores against the schemas: the ignored tests of crates/contracts/tests/golden.rs
#    (-- --ignored) with VOXSTRATA_GOLDEN_DIR=<out dir>/golden, and the golden geometry stores read
#    by zarr-python through the listing of their root (scripts/tests/test_geometry_zarr.py);
# 4. @voxstrata/contract (scripts/contract/pack-contract.sh, which builds the types from the
#    schemas and compiles the type test against them) into <out dir>/packages;
# 5. when the browser build of scripts/wasm/build.sh is there (target/wasm/artifacts.env; the
#    build with --browser writes none): its third-party notice, target/wasm/LICENSE-THIRD-PARTY
#    (scripts/licenses/notices.sh, which fails on a license outside the allowed set), then
#    @voxstrata/wasm (scripts/contract/pack-wasm.sh) into <out dir>/packages and the packed
#    package in Node, installed as a consumer installs it (wasm/js/test/packed.test.mjs, about a
#    minute, up to 4 GiB of wasm memory); else it says it skipped them, or with
#    VOXSTRATA_REQUIRE_WASM_BUILD=1 (CI, packages.yml) it fails (exit 1);
# 6. the tests of the packing scripts on these golden stores and this build
#    (scripts/tests/test_pack_contract.py and test_pack_wasm.py with VOXSTRATA_GOLDEN_DIR, and
#    with VOXSTRATA_REQUIRE_WASM_BUILD=1 when the browser build is there: their tests of a whole
#    package then fail instead of skipping when what they need is missing).
#
# Usage: scripts/contract/build.sh <voxstrata binary> <out dir>
#
# <out dir>/packages holds the tarballs afterwards, voxstrata-contract-<version>.tgz and (with the
# browser build) voxstrata-wasm-<version>.tgz, and nothing else: a tarball of an earlier run is
# removed first. VOXSTRATA_REQUIRE_COMMIT=1 (CI and the release) makes golden.sh and pack-wasm.sh
# refuse a build without its git commit. Needs cargo, git, Node and npm, uvx (steps 3 and 6), and
# with the browser build Python 3.11 and cargo-about at the version notices.sh pins. The
# steps run the repository's scripts relative to this one's directory (scripts/tests/
# test_contract_build.py runs a copy with stand-ins).
# Usage errors exit 2; a failed step exits with its status, after the name of the step.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
USAGE="usage: scripts/contract/build.sh <voxstrata binary> <out dir>"
[[ $# -eq 2 ]] || { echo "$USAGE" >&2; exit 2; }
[[ -x "$1" ]] || { echo "$1: not an executable (cargo build --release -p voxstrata)" >&2; exit 2; }
BIN="$(realpath "$1")"
OUT="$(realpath -m "$2")"
for tool in cargo git node npm uvx; do
  command -v "$tool" >/dev/null || { echo "build.sh: no $tool on PATH" >&2; exit 2; }
done
cd "$ROOT"
STARTED=$SECONDS

# step <name> <cmd...>: the command, with its name and wall time; a failure names the step.
step() {
  local name=$1 start=$SECONDS status=0
  shift
  echo "==> contract: $name"
  "$@" || status=$?
  if [[ $status -ne 0 ]]; then
    echo "contract: $name failed (status $status)" >&2
    exit "$status"
  fi
  echo "    $name: $((SECONDS - start)) s"
}

# Each command checks its status: errexit is off in a function called on the left of `||`.
schemas_current() {
  cargo run --quiet --locked -p contracts --example write-schemas || return
  git diff --exit-code --stat -- schemas ||
    { echo "schemas/ is stale: commit the schemas write-schemas wrote" >&2; return 1; }
  local untracked
  untracked="$(git ls-files --others --exclude-standard -- schemas)"
  [[ -z "$untracked" ]] ||
    { echo "schemas/ has schemas git does not track: $untracked" >&2; return 1; }
}

mkdir -p "$OUT/packages"
rm -f "$OUT"/packages/*.tgz

step "schemas current" schemas_current
step "golden stores" bash scripts/contract/golden.sh "$BIN" "$OUT/golden"
step "golden stores against the schemas" env VOXSTRATA_GOLDEN_DIR="$OUT/golden" \
  cargo test --quiet --locked -p contracts --test golden -- --ignored
step "golden geometry stores through zarr-python" env VOXSTRATA_GOLDEN_DIR="$OUT/golden" \
  uvx --with 'zarr>=3.1,<4' pytest -q -p no:cacheprovider scripts/tests/test_geometry_zarr.py
step "pack @voxstrata/contract (with the type test)" bash scripts/contract/pack-contract.sh \
  "$OUT/golden" "$OUT/packages"
wasm_build=0
if [[ -f target/wasm/artifacts.env ]]; then
  wasm_build=1
  step notices bash scripts/licenses/notices.sh target/wasm/LICENSE-THIRD-PARTY
  step "pack @voxstrata/wasm" bash scripts/contract/pack-wasm.sh "$OUT/packages"
  wasm_tgz=("$OUT"/packages/voxstrata-wasm-*.tgz)
  step "packed @voxstrata/wasm in Node" env VOXSTRATA_WASM_TGZ="${wasm_tgz[0]}" \
    HWLOC_COMPONENTS=-gl node --test wasm/js/test/packed.test.mjs
elif [[ "${VOXSTRATA_REQUIRE_WASM_BUILD:-}" == 1 ]]; then
  echo "contract: no browser build (target/wasm/artifacts.env), and" \
    "VOXSTRATA_REQUIRE_WASM_BUILD=1 requires @voxstrata/wasm: run scripts/wasm/build.sh" \
    "without --browser" >&2
  exit 1
else
  echo "==> contract: @voxstrata/wasm skipped: no browser build (target/wasm/artifacts.env;" \
    "run scripts/wasm/build.sh without --browser)"
fi
step "tests of the packing scripts" env VOXSTRATA_GOLDEN_DIR="$OUT/golden" \
  VOXSTRATA_REQUIRE_WASM_BUILD="$wasm_build" uvx pytest -q -p no:cacheprovider \
  scripts/tests/test_pack_contract.py scripts/tests/test_pack_wasm.py

echo "==> contract: $((SECONDS - STARTED)) s; the packages:"
ls -l "$OUT"/packages/*.tgz

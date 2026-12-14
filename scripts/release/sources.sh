#!/usr/bin/env bash
# The sources asset of a release, <out dir>/voxstrata-sources-<version>.tar: what a recipient of
# @voxstrata/wasm needs to build voxstrata.wasm again with another or a modified Mmg, which the
# LGPL-3.0 of Mmg lets them do (docs/licenses.md). Its directory voxstrata-sources-<version>/
# holds:
#
# - mmg/mmg-v<MMG_VERSION>.tar.gz: Mmg's source at its pinned version, the tarball the build
#   fetches (checked against MMG_SHA256 of deps/versions.env);
# - scripts/deps/patches/: the patches of the build (Mmg's, PETSc's and libCEED's) and their
#   README.md;
# - the wasi build scripts with their pins: scripts/deps/build-wasi.sh, fetch.sh and lib.sh,
#   scripts/wasm/build.sh, deps/versions.env and rust-toolchain.toml;
# - README: how to build voxstrata.wasm again against a changed Mmg and use it in the package;
# - GPL-3.0.txt and LGPL-3.0.txt (scripts/licenses/texts).
#
# The complete source of voxstrata.wasm is the voxstrata repository at the tag v<version>; the
# archive holds the parts which concern Mmg. It is deterministic: its entries sorted by name, mtime
# 0, uid and gid 0, the modes normalized (a+rX, u+w, go-w).
#
# Usage: scripts/release/sources.sh <version> <out dir>
#   <version>: X.Y.Z or X.Y.Z-rc.N (that of the release's tag).
# Mmg's tarball is deps/src/mmg-v<MMG_VERSION>.tar.gz; without it `scripts/deps/fetch.sh mmg`
# fetches it first (network), and nothing else. It prints the archive's path last. Usage errors
# exit 2, a tarball which is not the pinned one exits 1. The temporary directory is made under
# TMPDIR (default /tmp).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
USAGE="usage: scripts/release/sources.sh <version> <out dir>"
[[ $# -eq 2 ]] || { echo "$USAGE" >&2; exit 2; }
VERSION="$1"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] ||
  { echo "$VERSION: not a version X.Y.Z or X.Y.Z-rc.N" >&2; echo "$USAGE" >&2; exit 2; }
OUT="$(realpath -m "$2")"
# shellcheck source=SCRIPTDIR/../../deps/versions.env
. "$ROOT/deps/versions.env"

MMG="$ROOT/deps/src/mmg-v$MMG_VERSION.tar.gz"
[[ -f "$MMG" ]] || "$ROOT/scripts/deps/fetch.sh" mmg
echo "$MMG_SHA256  $MMG" | sha256sum --check --quiet ||
  { echo "$MMG: not the sha256 $MMG_SHA256 pinned in deps/versions.env" >&2; exit 1; }

NAME="voxstrata-sources-$VERSION"
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/sources.XXXXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
DIR="$STAGE/$NAME"
mkdir -p "$DIR/mmg" "$DIR/scripts/deps/patches" "$DIR/scripts/wasm" "$DIR/deps"

cp "$MMG" "$DIR/mmg/"
cp "$ROOT"/scripts/deps/patches/*.patch "$ROOT/scripts/deps/patches/README.md" \
  "$DIR/scripts/deps/patches/"
cp "$ROOT"/scripts/deps/{build-wasi.sh,fetch.sh,lib.sh} "$DIR/scripts/deps/"
cp "$ROOT/scripts/wasm/build.sh" "$DIR/scripts/wasm/"
cp "$ROOT/deps/versions.env" "$DIR/deps/"
cp "$ROOT/rust-toolchain.toml" "$DIR/"
cp "$ROOT"/scripts/licenses/texts/{GPL-3.0.txt,LGPL-3.0.txt} "$DIR/"
# Mmg's patches as lib.sh's apply_patches takes them: mmg-<NNNN>-* in every build, then
# mmg-wasi-<NNNN>-* in the wasm32-wasip1 build.
mmg_patches="$(
  shopt -s nullglob
  cd "$ROOT/scripts/deps/patches"
  patches=(mmg-[0-9]*.patch mmg-wasi-[0-9]*.patch)
  if [[ ${#patches[@]} -eq 0 ]]; then
    echo "  (none)"
  else
    printf '  %s\n' "${patches[@]}"
  fi
)"

cat >"$DIR/README" <<EOF
The sources of Mmg in voxstrata.wasm of @voxstrata/wasm $VERSION
=================================================================

voxstrata.wasm, the WebAssembly module of the npm package @voxstrata/wasm $VERSION (a release of
voxstrata, https://github.com/matthiaskoenig/voxstrata, tag v$VERSION), links the 3D library of
Mmg $MMG_VERSION (https://github.com/MmgTools/mmg) statically, through its bindings
crates/mmg-sys. Mmg is under the GNU
Lesser General Public License 3.0 or later (LGPL-3.0.txt, which adds its terms to those of
GPL-3.0.txt). This archive holds what you need to build voxstrata.wasm again with another or a
modified Mmg and to use it in place of the package's:

- mmg/mmg-v$MMG_VERSION.tar.gz: Mmg's source, the tarball the build fetches from
  https://github.com/MmgTools/mmg/archive/v$MMG_VERSION.tar.gz
  (sha256 $MMG_SHA256);
- scripts/deps/patches/: the patches the build applies, to Mmg:
$mmg_patches
  and to PETSc and libCEED; their README.md says why;
- the build scripts and their pins: scripts/deps/build-wasi.sh (Mmg, PETSc and libCEED for
  wasm32-wasip1), scripts/deps/fetch.sh and lib.sh, scripts/wasm/build.sh (voxstrata.wasm),
  deps/versions.env (the versions and sha256 of the sources, the version of wasi-sdk) and
  rust-toolchain.toml (the Rust toolchain);
- GPL-3.0.txt and LGPL-3.0.txt.

The complete source of voxstrata.wasm is the voxstrata repository at the tag v$VERSION, which
holds these files at the same paths. The build fetches the other sources from upstream, at the
versions of deps/versions.env (scripts/deps/fetch.sh, scripts/wasm/build.sh):

- PETSc $PETSC_VERSION: the tag $PETSC_VERSION of the git repository
  https://gitlab.com/petsc/petsc.git;
- libCEED $LIBCEED_VERSION: the tag $LIBCEED_VERSION of the git repository
  https://github.com/CEED/libCEED.git;
- f2cblaslapack $F2CBLASLAPACK_VERSION:
  https://web.cels.anl.gov/projects/petsc/download/externalpackages/f2cblaslapack-$F2CBLASLAPACK_VERSION.tar.gz
  (sha256 $F2CBLASLAPACK_SHA256);
- wasi-sdk $WASI_SDK_VERSION, the compiler, wasi-libc and compiler-rt:
  https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-${WASI_SDK_VERSION%%.*}/wasi-sdk-$WASI_SDK_VERSION-x86_64-linux.tar.gz
  (sha256 $WASI_SDK_SHA256);
- sbmlsim-core: the commit $SBMLSIM_CORE_KERNEL_REV of the git repository
  $SBMLSIM_CORE_REPO, and the Rust crates of the Cargo.lock files of
  voxstrata, by cargo.

To build voxstrata.wasm with a changed Mmg:

1. Check out voxstrata at the tag:
     git clone --branch v$VERSION https://github.com/matthiaskoenig/voxstrata.git
   and install wasi-sdk $WASI_SDK_VERSION (https://github.com/WebAssembly/wasi-sdk, as
   WASI_SDK_PATH, default ~/opt/wasi-sdk) and the Rust toolchain of rust-toolchain.toml (rustup
   installs it), with git, curl, CMake and Python 3.
2. Change Mmg in one of two ways:
   - a patch: put it into scripts/deps/patches as mmg-<NNNN>-<name>.patch, with a number after
     those above; the build applies every mmg-[0-9]* patch to Mmg's source, in the order of the
     numbers, with git apply (apply_patches of scripts/deps/lib.sh);
   - another source: put its tarball (one top directory, as Mmg's releases have) as
     deps/src/mmg-v$MMG_VERSION.tar.gz and set MMG_SHA256 in deps/versions.env to its sha256
     (scripts/deps/fetch.sh refuses a tarball of another sha256). Remove patches which no longer
     apply. A version of Mmg with another API than $MMG_VERSION may need changes of
     crates/mmg-sys.
3. Build the wasi dependencies, Mmg among them, into deps/install/wasi:
     WASI_SDK_PATH=~/opt/wasi-sdk scripts/deps/build-wasi.sh
   It fetches the pinned sources of PETSc and libCEED into deps/src (network), applies the
   patches, builds Mmg (libmmg3d.a among its libraries) and PETSc (without Mmg).
4. Build voxstrata.wasm against them:
     scripts/wasm/build.sh --browser
   which links libmmg3d.a into target/wasm/voxstrata.wasm (and needs network for the first
   checkout of sbmlsim-core).
5. Use it: replace voxstrata.wasm of the installed package (node_modules/@voxstrata/wasm/
   voxstrata.wasm) with target/wasm/voxstrata.wasm, or pass its bytes as \`voxstrata\` to
   createSimulation (the package's README). The module's exports and imports do not depend on
   Mmg, so the package's JavaScript runs it as it runs the one it ships.
EOF

mkdir -p "$OUT"
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner --mode=a+rX,u+w,go-w \
  --format=gnu -cf "$OUT/$NAME.tar.part" -C "$STAGE" "$NAME"
mv "$OUT/$NAME.tar.part" "$OUT/$NAME.tar"
echo "$NAME.tar: $(wc -c <"$OUT/$NAME.tar") bytes"
echo "$OUT/$NAME.tar"

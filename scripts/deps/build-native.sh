#!/usr/bin/env bash
# Build PETSc (without PT-Scotch and Mmg), Mmg (for the 3D bindings of crates/mmg-sys) and
# libCEED (CPU backends) into deps/install/native-<mode>.
# Usage: build-native.sh <debug|check|opt>
# debug: -O0 -g with PETSc's debugging (gdb sessions); check: -O2 -g with PETSc's debugging checks, no
# -march=native (portable, so CI can cache it): the tests; opt: -O3 -march=$DEPS_MARCH without
# debugging. JOBS (default: the number of CPUs) bounds the parallel builds. DEPS_MARCH (default:
# native) is the target of opt: on a cluster whose nodes differ, a level all of them run, such as
# x86-64-v3.
set -euo pipefail

# Reproducible floating point: no FMA contraction, no fast-math (same numbers on every target).
FP="-ffp-contract=off -fno-fast-math"
MODE="${1:-}"
case "$MODE" in
  debug) DEBUGGING=1; BUILD_TYPE=Debug; FLAGS="-O0 -g $FP" ;;
  check) DEBUGGING=1; BUILD_TYPE=Debug; FLAGS="-O2 -g $FP" ;;
  opt) DEBUGGING=0; BUILD_TYPE=Release; FLAGS="-O3 -DNDEBUG -march=${DEPS_MARCH:-native} $FP" ;;
  *) echo "usage: $0 <debug|check|opt>" >&2; exit 2 ;;
esac

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
# `__FILE__` relative (PETSc's tracebacks name deps/build/petsc-<mode>/src/... as
# petsc-<mode>/src/...), as in the wasm build; the debug information keeps the absolute paths,
# which a debugger needs.
FLAGS+=" -fmacro-prefix-map=$ROOT/deps/build/="
# shellcheck source=SCRIPTDIR/../../deps/versions.env
. "$ROOT/deps/versions.env"
SRC="$ROOT/deps/src"
PREFIX="$ROOT/deps/install/native-$MODE"
JOBS="${JOBS:-$(nproc)}"
DEPS_SRC="$SRC"
DEPS_PATCHES="$ROOT/scripts/deps/patches"
# shellcheck source=SCRIPTDIR/lib.sh
. "$ROOT/scripts/deps/lib.sh"

"$ROOT/scripts/deps/fetch.sh"
mkdir -p "$PREFIX" "$ROOT/deps/build"

# libCEED first (no dependency on PETSc); CPU backends only.
rm -rf "$ROOT/deps/build/libceed-$MODE"
cp -a "$ROOT/deps/src/libceed" "$ROOT/deps/build/libceed-$MODE"
(
  cd "$ROOT/deps/build/libceed-$MODE"
  make -j"$JOBS" install prefix="$PREFIX" OPT="$FLAGS" CC=mpicc
)

# Mmg, the 3D remesher of the mesher, as static libraries which crates/mmg-sys links into the
# Rust binaries (so position independent: Mmg's CMake means to make its static libraries so, but
# its test compares strings as numbers), with its patches (scripts/deps/patches/README.md),
# configured as in build-wasi.sh. Compiled with the C flags of PETSc, by its compiler. PETSc
# itself is built without Mmg.
build_mmg native "$ROOT/deps/build/mmg-$MODE" "$PREFIX" "$BUILD_TYPE" "$FLAGS" \
  -DCMAKE_C_COMPILER=mpicc -DBUILD_SHARED_LIBS=OFF -DCMAKE_POSITION_INDEPENDENT_CODE=ON

# PETSc with its own BLAS/LAPACK, without PT-Scotch and Mmg (the mesh is partitioned by
# crates/partition), no C++ or Fortran. Every package comes from a pinned tarball in deps/src
# (fetch.sh), and the patches of every build are applied (scripts/deps/patches).
rm -rf "$ROOT/deps/build/petsc-$MODE"
cp -a "$ROOT/deps/src/petsc" "$ROOT/deps/build/petsc-$MODE"
apply_patches petsc "$ROOT/deps/build/petsc-$MODE" native
(
  cd "$ROOT/deps/build/petsc-$MODE"
  unset PETSC_DIR PETSC_ARCH
  ./configure --prefix="$PREFIX" --with-cc=mpicc --with-cxx=0 --with-fc=0 \
    --download-f2cblaslapack="$SRC/f2cblaslapack-$F2CBLASLAPACK_VERSION.tar.gz" \
    --with-shared-libraries=1 \
    --with-debugging="$DEBUGGING" COPTFLAGS="$FLAGS"
  make -j"$JOBS" all
  make install
)

# PETSc without PT-Scotch (the mesh is partitioned by crates/partition) and without Mmg (the 3D
# bindings link Mmg themselves).
[[ -f "$PREFIX/include/petscconf.h" ]] ||
  { echo "error: no petscconf.h in $PREFIX/include" >&2; exit 1; }
for package in PTSCOTCH:PT-Scotch MMG:Mmg; do
  if grep -q "^#define PETSC_HAVE_${package%%:*} " "$PREFIX/include/petscconf.h"; then
    echo "error: PETSc in $PREFIX has ${package#*:}" >&2
    exit 1
  fi
done

cat > "$PREFIX/env.sh" <<ENV
export PETSC_DIR="$PREFIX"
export CEED_DIR="$PREFIX"
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig\${PKG_CONFIG_PATH:+:\$PKG_CONFIG_PATH}"
export LD_LIBRARY_PATH="$PREFIX/lib\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}"
ENV
echo "built $MODE into $PREFIX"

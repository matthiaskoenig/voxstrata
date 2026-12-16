#!/usr/bin/env bash
# Writes the keys of the cached dependencies to $GITHUB_OUTPUT, the one definition of them for
# every workflow (.github/actions/deps):
#
# - native: the runner's OS release and MPI, the pinned versions (but sbmlsim-core's, which only
#   the browser build uses), and SCRIPTS_HASH, the build scripts and the patches; empty when the
#   caller asks for no native dependencies (NATIVE=none), so that a job which asks for them
#   without naming its MPI fails here instead of restoring a build against another one;
# - wasi: the same versions and scripts, without the image and the MPI (wasi-sdk builds them);
# - sbmlsim-js: sbmlsim-core's revision.
#
# The environment: MODE (the build of build-native.sh), MPI_PACKAGES (the image's MPI packages,
# one word each), NATIVE (none, build or require) and SCRIPTS_HASH (hashFiles of the build
# scripts and the patches, which only a workflow expression can compute). Run from the root of
# the checkout.
set -euo pipefail

versions="$(grep -v '^SBMLSIM_CORE_' deps/versions.env | sha256sum | cut -c1-16)"
native_key=''
if [ "$NATIVE" != none ]; then
  [ -n "$MPI_PACKAGES" ] ||
    { echo "::error::the native dependencies need the input mpi-packages"; exit 1; }
  # shellcheck source=/dev/null
  . /etc/os-release
  # shellcheck disable=SC2086 # MPI_PACKAGES is a list of packages, one word each
  mpi="$(dpkg-query --showformat='${Package}-${Version}+' --show $MPI_PACKAGES)"
  native_key="deps-$MODE-$ID-$VERSION_ID-$(uname -m)-${mpi%+}-$versions-$SCRIPTS_HASH"
fi
{
  echo "native=$native_key"
  echo "wasi=deps-wasi-$(uname -m)-$versions-$SCRIPTS_HASH"
  # shellcheck source=/dev/null
  echo "sbmlsim-js=sbmlsim-js-$(. deps/versions.env && echo "$SBMLSIM_CORE_KERNEL_REV")"
} >> "$GITHUB_OUTPUT"

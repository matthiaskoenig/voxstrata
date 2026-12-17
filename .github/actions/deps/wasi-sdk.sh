#!/usr/bin/env bash
# Installs the pinned wasi-sdk (deps/versions.env) into $RUNNER_TEMP/wasi-sdk and puts
# WASI_SDK_PATH in the environment of the job: the browser build links against it, and bindgen
# uses its libclang for every target (petsc-sys/build.rs). The archive must match the pinned
# sha256. Run by .github/actions/deps, from the root of the checkout.
set -euo pipefail

# shellcheck source=SCRIPTDIR/../../../deps/versions.env
. deps/versions.env
WASI_SDK_PATH="$RUNNER_TEMP/wasi-sdk"
archive="$RUNNER_TEMP/wasi-sdk.tar.gz"
curl -fsSL --retry 5 --retry-all-errors -o "$archive" \
  "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-${WASI_SDK_VERSION%%.*}/wasi-sdk-${WASI_SDK_VERSION}-x86_64-linux.tar.gz"
echo "$WASI_SDK_SHA256  $archive" | sha256sum --check --strict
mkdir -p "$WASI_SDK_PATH"
tar xzf "$archive" --strip-components=1 -C "$WASI_SDK_PATH"
rm "$archive"
echo "WASI_SDK_PATH=$WASI_SDK_PATH" >> "$GITHUB_ENV"

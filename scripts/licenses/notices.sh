#!/usr/bin/env bash
# The third-party notice of @voxstrata/wasm (LICENSE-THIRD-PARTY): the preamble
# (scripts/licenses/preamble.txt) with the package's license expression, then 1. the crates of
# voxstrata.wasm by cargo-about (about.toml, about.hbs), 2. the hand entries of
# scripts/licenses/hand-entries.toml with their texts (the C libraries voxstrata.wasm links and the
# Rust standard library with its vendored notices), 3. the crates of sbmlsim-core's compiler.wasm
# and mathlib.wasm by cargo-about. notices.py beside this script has the details.
#
# Usage: scripts/licenses/notices.sh <out file> | --check | --cargo-about-version
#        | --vendor-rust-notices
#   <out file>: writes the notice (scripts/contract/build.sh: target/wasm/LICENSE-THIRD-PARTY);
#   --check: the checks alone (scripts/check.sh, CI);
#   --cargo-about-version: prints the pinned version of cargo-about, which CI installs;
#   --vendor-rust-notices: copies the notices of the Rust standard library of the toolchain of
#   rust-toolchain.toml into scripts/licenses/texts (after a new toolchain).
# Exit 1 when a check fails:
# - a hand entry's version is not its pin's, one of its texts is missing, or one of its `uses` is
#   no term of its license expression;
# - the vendored notices of the Rust standard library are not those of the toolchain of
#   rust-toolchain.toml;
# - a crate's license falls outside the allowed set of about.toml, a crate has no license text of
#   its own, or a clarification of about.toml no longer applies;
# - a module's crates hold sbmlsim-core's engine (sbmlsim-csolvers, sbmlsim-host, sbmlsim-batch),
#   which voids the MIT clarification of sbmlsim-fit and sbmlsim-petab;
# - the crates' sbmlsim-core is not SBMLSIM_CORE_KERNEL_REV, or its Rust toolchain is not ours;
# - the license of wasm/js/package.json is not an AND of exactly the licenses the notice names.
# Exit 2 on usage errors, and without cargo, rustc or cargo-about at its pinned version.
# Before cargo-about (which runs `cargo metadata --frozen`, needing the crates of every platform),
# `cargo fetch --locked` for every target fills cargo's cache for each workspace it reads:
# crates/voxstrata-wasm and sbmlsim-core's checkout. Offline: CARGO_NET_OFFLINE=true, which cargo
# honours, so that the fetch takes the cache alone (it fails on a crate the cache lacks).
# Needs Python 3.11 or newer, cargo, rustc and cargo-about.
set -euo pipefail

# The directory of this script without dirname: PATH may hold python3 alone.
here="${BASH_SOURCE[0]%/*}"
[[ "$here" != "${BASH_SOURCE[0]}" ]] || here=.
exec python3 "$here/notices.py" "$@"

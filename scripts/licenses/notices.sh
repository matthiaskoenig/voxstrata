#!/usr/bin/env bash
# The third-party notice of @voxstrata/wasm (LICENSE-THIRD-PARTY): the crates of voxstrata.wasm
# by cargo-about (about.toml, about.hbs) and the hand entries of scripts/licenses/hand-entries.toml
# with their texts. notices.py beside this script has the details.
#
# Usage: scripts/licenses/notices.sh <out file> | --check | --cargo-about-version
#   <out file>: writes the notice (scripts/contract/build.sh: target/wasm/LICENSE-THIRD-PARTY);
#   --check: the checks alone (scripts/check.sh, CI);
#   --cargo-about-version: prints the pinned version of cargo-about, which CI installs.
# Exit 1 when a check fails (a hand entry against its pin or without its texts, a crate's license
# outside the allowed set of about.toml, a crate without its own license text, a clarification
# which no longer applies), 2 on usage errors and without cargo-about at its pinned version.
# Needs Python 3.11 or newer, cargo and cargo-about.
set -euo pipefail

# The directory of this script without dirname: PATH may hold python3 alone.
here="${BASH_SOURCE[0]%/*}"
[[ "$here" != "${BASH_SOURCE[0]}" ]] || here=.
exec python3 "$here/notices.py" "$@"

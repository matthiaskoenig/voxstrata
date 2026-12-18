#!/usr/bin/env bash
# The size guard of a cached Cargo target directory (.github/workflows/wasm.yml and packages.yml).
# Their caches of the whole target directory fall back to an older entry (restore-keys) when a
# lock or the workflow changed, so that a version bump or a dependency update compiles only what
# changed. The artifacts which no longer serve (the crates of the old version, of an old
# dependency) stay in it and would pile up from one entry to the next; this guard bounds them.
#
# Usage: scripts/ci/target_size.sh record|check <target dir>
#   record: writes <target dir>/.fresh-bytes, the size of the directory, unless it is there: the
#           size of a build from scratch, which every later entry restored from it carries along.
#   check:  after a restore of an older entry, removes <target dir> when it is over 1.5 times
#           its .fresh-bytes (MAX_GROWTH_PERCENT, default 150), so that the build starts from
#           scratch and the next entry is fresh; an entry without .fresh-bytes gets its own size
#           as the record.
# It prints what it found. Usage errors exit 2.
set -euo pipefail

USAGE="usage: scripts/ci/target_size.sh record|check <target dir>"
[[ $# -eq 2 ]] || { echo "$USAGE" >&2; exit 2; }
MODE=$1
TARGET=$2
MAX_GROWTH_PERCENT=${MAX_GROWTH_PERCENT:-150}
[[ "$MODE" == record || "$MODE" == check ]] || { echo "$USAGE" >&2; exit 2; }
if [[ ! -d "$TARGET" ]]; then
  echo "$TARGET: no target directory"
  exit 0
fi
RECORD="$TARGET/.fresh-bytes"
bytes=$(du -sb "$TARGET" | cut -f1)

if [[ ! -f "$RECORD" ]]; then
  echo "$bytes" >"$RECORD"
  echo "$TARGET: $bytes bytes, recorded as its fresh size"
  exit 0
fi
fresh=$(<"$RECORD")
[[ "$fresh" =~ ^[0-9]+$ && "$fresh" -gt 0 ]] ||
  { echo "$RECORD: not a size ($fresh)" >&2; exit 2; }
growth=$((bytes * 100 / fresh))
echo "$TARGET: $bytes bytes, $growth % of its fresh size ($fresh bytes)"
if [[ "$MODE" == check && $growth -gt $MAX_GROWTH_PERCENT ]]; then
  echo "$TARGET: over $MAX_GROWTH_PERCENT % of its fresh size: removed, the build starts from scratch"
  rm -rf "$TARGET"
fi

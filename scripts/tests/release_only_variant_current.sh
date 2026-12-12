#!/usr/bin/env bash
# Freshness check of the generated cell model testdata/models/spt_release_only.xml: it is
# scripts/models/release_only_variant.py's output from testdata/models/spt_liver_cell.xml, byte
# for byte, as for the bile variant (scripts/tests/bile_variant_current.sh). An edit of the plain
# model or of the script without regenerating the variant fails here, naming the command that
# regenerates it. Needs uv (the script's python-libsbml, pinned as in its header). Exits nonzero
# on any failure.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

plain=testdata/models/spt_liver_cell.xml
variant=testdata/models/spt_release_only.xml
regenerate=(uv run --no-project --with python-libsbml==5.20.4 python3
  scripts/models/release_only_variant.py)
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
"${regenerate[@]}" "$plain" "$scratch/variant.xml"
if ! cmp -s "$scratch/variant.xml" "$variant"; then
  echo "$variant is not scripts/models/release_only_variant.py's output from $plain;" \
    "regenerate it:" >&2
  echo "  ${regenerate[*]} $plain $variant" >&2
  diff -u "$variant" "$scratch/variant.xml" | head -40 >&2 || true
  exit 1
fi
echo "$variant is current"

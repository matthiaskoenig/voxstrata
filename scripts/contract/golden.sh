#!/usr/bin/env bash
# The golden stores of @voxstrata/contract: every case of testdata/golden/cases.json run by the
# given voxstrata into <out dir>/<case>/ (`voxstrata run <study> --out <out dir>/<case> <args>`;
# a case of kind `import` runs `voxstrata import <model> --out <out dir>/<case> <args>`, which
# writes a geometry/1 store, the store itself being <out dir>/<case>), and <out dir>/manifest.json
# naming what they are. The viewer's readers test against them, and
# crates/contracts/tests/golden.rs checks them against the schemas (VOXSTRATA_GOLDEN_DIR).
#
# Usage: scripts/contract/golden.sh <voxstrata binary> <out dir>
#
# Each case runs with HWLOC_COMPONENTS=-gl through run_sim of scripts/lib/proc.sh (on the CPUs
# PROC_CPUS, default 0-9, at nice 10), its output in a log printed when it fails. The script
# fails on a run that fails, a case over 300 s (the run is ended at the limit) or over 4 MB
# (`du -sb` of its directory, 4,000,000 bytes), and a store whose format (`version` of the root
# attributes of result.zarr, or `contract` under their key `voxstrata`) is not the formats of its
# case (of a case of kind `import` the `format` under the key `voxstrata` of the root attributes
# of its store). Each case's directory is replaced; <out dir> may hold nothing but the cases and the
# manifest, since the package packs it whole.
#
# manifest.json: {"voxstrata": <the workspace's version>, "commit": <12 hex digits>,
# "sbmlsim_core": <version>, "formats": [<every store's format, sorted, once>], "cases": [{"name",
# "study" (a case of kind `import` has "model" instead), "formats", "files": {<path relative to
# the case>: <sha256>}}]}. The commit and the
# sbmlsim-core version are those of the run record of the first case (the group `run` of its
# store), whose voxstrata version must be the workspace's ([workspace.package] of Cargo.toml).
# A binary built outside a git checkout records the commit `unknown`, which the manifest then holds;
# with VOXSTRATA_REQUIRE_COMMIT=1 (CI and the release workflow, scripts/contract/pack-wasm.sh
# too) it is refused instead.
# No process it starts outlives it (scripts/lib/proc.sh).
# shellcheck source=scripts/lib/proc.sh
source "$(dirname "${BASH_SOURCE[0]}")/../lib/proc.sh"
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
USAGE="usage: scripts/contract/golden.sh <voxstrata binary> <out dir>"
[[ $# -eq 2 ]] || { echo "$USAGE" >&2; exit 2; }
BIN="$(realpath "$1")"
OUT="$(realpath -m "$2")"
GOLDEN="$ROOT/testdata/golden"
LIMIT_S=300
MAX_BYTES=4000000

[[ -x "$BIN" ]] || { echo "$BIN: not an executable" >&2; exit 2; }
mapfile -t NAMES < <(python3 -c '
import json, sys
for case in json.load(open(sys.argv[1])):
    print(case["name"])
' "$GOLDEN/cases.json")
mkdir -p "$OUT"
for entry in "$OUT"/* "$OUT"/.[!.]*; do
  [[ -e "$entry" ]] || continue
  name="$(basename "$entry")"
  [[ "$name" == manifest.json ]] && continue
  printf '%s\n' "${NAMES[@]}" | grep -qxF -- "$name" ||
    { echo "$OUT holds $name, which is no case: another <out dir>, or remove it" >&2; exit 2; }
done
rm -f "$OUT/manifest.json"
LOGS="$(mktemp -d "${TMPDIR:-/tmp}/golden-logs.XXXXXXXX")"
# On exit the logs go, then proc.sh's cleanup runs, which takes the script's status from `$?`.
cleanup() {
  local code=$?
  set +e
  rm -rf "$LOGS"
  (exit "$code")
  proc_cleanup
}
trap cleanup EXIT

for name in "${NAMES[@]}"; do
  mapfile -d '' -t spec < <(python3 -c '
import json, sys
case = next(c for c in json.load(open(sys.argv[1])) if c["name"] == sys.argv[2])
kind = case.get("kind", "run")
source = case["model"] if kind == "import" else case["study"]
sys.stdout.write("\0".join([kind, source, *case["args"]]) + "\0")
' "$GOLDEN/cases.json" "$name")
  kind="${spec[0]}"
  study="${spec[1]}"
  args=("${spec[@]:2}")
  dir="$OUT/$name"
  rm -rf "$dir"
  mkdir -p "$dir"
  log="$LOGS/$name.log"
  start="$(date +%s%N)"
  status=0
  [[ "$kind" == run || "$kind" == import ]] ||
    { echo "$name: the kind $kind is neither run nor import" >&2; exit 2; }
  HWLOC_COMPONENTS=-gl run_sim "${LIMIT_S}s" "$BIN" "$kind" "$GOLDEN/$study" --out "$dir" \
    "${args[@]}" > "$log" 2>&1 || status=$?
  ms=$((($(date +%s%N) - start) / 1000000))
  if [[ $status -eq 124 ]]; then
    echo "$name: over $LIMIT_S s, ended at the limit" >&2
    tail -20 "$log" >&2
    exit 1
  elif [[ $status -ne 0 ]]; then
    echo "$name: the run failed ($status)" >&2
    tail -40 "$log" >&2
    exit 1
  fi
  bytes="$(du -sb "$dir" | cut -f1)"
  printf '%s: %d.%03d s, %d bytes\n' "$name" $((ms / 1000)) $((ms % 1000)) "$bytes"
  [[ $ms -le $((LIMIT_S * 1000)) ]] || { echo "$name: over $LIMIT_S s" >&2; exit 1; }
  [[ $bytes -le $MAX_BYTES ]] ||
    { echo "$name: $bytes bytes, over $MAX_BYTES (4 MB)" >&2; exit 1; }
done

python3 - "$ROOT" "$OUT" <<'PY'
import hashlib
import json
import os
import re
import sys
import tomllib
from pathlib import Path

root, out = Path(sys.argv[1]), Path(sys.argv[2])
cases = json.loads((root / "testdata/golden/cases.json").read_text())
workspace = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"]


def attributes(group: Path) -> dict:
    return json.loads((group / "zarr.json").read_text())["attributes"]


def fail(message: str) -> None:
    sys.exit(f"golden.sh: {message}")


def store_format(case_dir: Path) -> str:
    if not (case_dir / "result.zarr").exists():
        return attributes(case_dir)["voxstrata"]["format"]
    root_attributes = attributes(case_dir / "result.zarr")
    if "voxstrata" in root_attributes:
        return root_attributes["voxstrata"]["contract"]
    return root_attributes["version"]


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


first = out / cases[0]["name"] / "result.zarr" / "run"
if not (first / "zarr.json").is_file():
    fail(f"{cases[0]['name']} has no run record (the group run of its store)")
run = attributes(first)
if run["voxstrata"]["version"] != workspace:
    fail(f"the binary is voxstrata {run['voxstrata']['version']}, the workspace {workspace}")
commit = run["voxstrata"]["commit"]
if os.environ.get("VOXSTRATA_REQUIRE_COMMIT") == "1" and not re.fullmatch(
    "[0-9a-f]{12}", commit
):
    fail(f"the binary records the commit {commit!r}: build it in a git checkout")

entries = []
for case in cases:
    case_dir = out / case["name"]
    formats = [store_format(case_dir)]
    if formats != case["formats"]:
        fail(f"{case['name']}: the store is {formats}, cases.json says {case['formats']}")
    files = sorted(p for p in case_dir.rglob("*") if p.is_file())
    entries.append({
        "name": case["name"],
        **({"model": case["model"]} if "model" in case else {"study": case["study"]}),
        "formats": formats,
        "files": {p.relative_to(case_dir).as_posix(): sha256(p) for p in files},
    })

manifest = {
    "voxstrata": workspace,
    "commit": commit,
    "sbmlsim_core": run["sbmlsim_core"],
    "formats": sorted({f for entry in entries for f in entry["formats"]}),
    "cases": entries,
}
(out / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
print(f"{out / 'manifest.json'}: voxstrata {workspace} ({manifest['commit']}), "
      f"formats {', '.join(manifest['formats'])}")
PY
echo "$(du -sb "$OUT" | cut -f1) bytes in $OUT"

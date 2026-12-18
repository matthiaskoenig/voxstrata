#!/usr/bin/env bash
# The slide importer end to end on the latest analysis of the APAP dose series (not part of CI: the
# slides are not in the repository).
#
# Per case (the one 500 um field of FIELD, then the whole section of every slide of SLIDES):
# 1. inputs: slideviz scripts/mesh_inputs.py (uv environment): the tissue outline, lumina, lumen
#    classes, necrosis and CYP2E1 of the field (--centre ROW COL --size-um 500) or the section;
# 2. polygons: slideviz mesh/polygons.py (pixi environment), --tolerance-um 2, variant follow;
# 3. scene: slideviz scripts/write_scene.py (uv), --size-um 5:20, the zonation, cyp2e1 and
#    necrosis maps;
# 4. model: a model/1 file written from that scene beside it (as
#    testdata/studies/slide_fields/281mg_m1/field.model.json): the slide, the polygons as source
#    `field` (the field) or `section` (a section), the three maps as rasters, the tissues necrotic
#    and surviving and one selection per edge tag of the polygons file;
# 5. import: `voxstrata import` (release build) under /usr/bin/time -v.
# A step that fails, the writing of the model and the reading of the import's counts included, is
# recorded (command, exit status, last lines of its output) in the case's result.json and the run
# goes on with the next case. OUT/results.json gathers every case.
#
# The predictions: OUT/predictions holds a link to every file of SLIDEVIZ_DATA/predictions but the
# maps of a slide which are not on a level of its H&E slide (scripts/e2e/slide_import/grids.py, the
# check of mesh_inputs.py and write_scene.py): with REGENERATE=auto these are made anew there, the
# lumen mask by slideviz's necrosis_lumen.slide_lumen (scripts/e2e/slide_import/slide_lumen.py; the
# per-tile necrosis predictions of necrosis_lumen.py are not available) and the lobules file by
# slideviz scripts/zonation_layers.py. OUT/predictions/regenerated.tsv lists what was made anew.
# OUT/predictions is made afresh at the start of every run, so a reused OUT takes nothing made
# anew by an earlier run (and REGENERATE=none takes the data as it is).
#
# Every step runs through `run_sim` of scripts/lib/proc.sh: confined to the CPUs PROC_CPUS (0-9) at
# nice 10, with a wall-clock limit, and taken down with the script however it ends; the slides run
# one after the other.
#
# Needs uv, pixi, jq and GNU time. Nothing is written into SLIDEVIZ_DATA or SLIDEVIZ_REPO.
# Settings (environment variables, defaults in brackets):
#   SLIDEVIZ_DATA   slides (<stem>.crop and sidecars) with predictions/
#                   [/data/koeniglab/image.analysis/mouse_apap_dose_series/slideviz]
#   SLIDEVIZ_REPO   the slideviz checkout, with its uv environment .venv and its pixi environment
#                   mesh/.pixi, used as they are (uv --frozen --no-sync, pixi --as-is: nothing is
#                   installed or synced) [~/git/slideviz]
#   SLIDES          H&E slide stems of the whole sections, may be empty [every mouse_apap_*_he slide
#                   of SLIDEVIZ_DATA with <slide>_he_lumen.npz, <slide>_he_necrosis.npz,
#                   <slide>_cyp2e1_readout.npz and <slide>_cyp2e1_lobules.npz in predictions/]
#   FIELD           "SLIDE ROW COL" of the 500 um field, centre in H&E level-0 pixels, may be empty
#                   [mouse_apap_281mg_m1_he 11656 28904, the field of testdata/studies/slide_fields]
#   REGENERATE      auto: make the maps which are off their slide's grid anew; none: the data as it
#                   is [auto]
#   OUT             output folder [$CARGO_TARGET_DIR/e2e/slide_import, else target/e2e/slide_import]
#   LIMIT           wall-clock limit of each step, a `timeout` duration [2h]
#   PROC_CPUS       the CPUs of the steps and the build, for taskset [0-9]
#   PIXI            pixi for the mesh environment of slideviz [~/.pixi/bin/pixi]
#   BUILD           1: build the release binary first (sourcing PETSC_ENV), 0: use it as it is [1]
#   PETSC_ENV       env.sh of the PETSc/libCEED install [deps/install/native-opt/env.sh]
# shellcheck source=scripts/lib/proc.sh
source "$(dirname "${BASH_SOURCE[0]}")/../lib/proc.sh"
set -euo pipefail
shopt -s nullglob

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
SLIDEVIZ_DATA=${SLIDEVIZ_DATA:-/data/koeniglab/image.analysis/mouse_apap_dose_series/slideviz}
SLIDEVIZ_REPO=$(realpath "${SLIDEVIZ_REPO:-$HOME/git/slideviz}")
FIELD=${FIELD-mouse_apap_281mg_m1_he 11656 28904}
REGENERATE=${REGENERATE:-auto}
TARGET=${CARGO_TARGET_DIR:-$ROOT/target}
OUT=$(realpath -m "${OUT:-$TARGET/e2e/slide_import}")
LIMIT=${LIMIT:-2h}
PIXI=${PIXI:-$HOME/.pixi/bin/pixi}
# No bytecode of slideviz's modules in its checkout (uv's and pixi's Python inherit it).
export PYTHONDONTWRITEBYTECODE=1
BUILD=${BUILD:-1}
PETSC_ENV=${PETSC_ENV:-$ROOT/deps/install/native-opt/env.sh}
VOXSTRATA=$TARGET/release/voxstrata
HELPERS=$ROOT/scripts/e2e/slide_import
DATA_P=$SLIDEVIZ_DATA/predictions
P=$OUT/predictions
# the prediction files of a slide (after its stem without the stain) which the steps read
MAPS=(_he_lumen.npz _he_necrosis.npz _cyp2e1_readout.npz _cyp2e1_lobules.npz)

case $REGENERATE in
    auto | none) ;;
    *) echo "REGENERATE is auto or none, not $REGENERATE" >&2; exit 1 ;;
esac

log() { printf '[%s] %s\n' "$(date +%H:%M:%S)" "$*"; }

# Python in slideviz's uv environment, as it is (no sync).
uv_py() { uv run --quiet --frozen --no-sync --project "$SLIDEVIZ_REPO" python "$@"; }

# The H&E slide file of a slide stem without the stain.
he_file() {
    local found=("$SLIDEVIZ_DATA/$1"_he.{crop,zarr,ome.tiff})
    local path
    for path in "${found[@]}"; do
        [[ -e $path ]] && { printf '%s\n' "$path"; return; }
    done
    return 1
}

# The default SLIDES: every H&E slide with its four prediction files.
default_slides() {
    local path stem suffix ok
    for path in "$SLIDEVIZ_DATA"/mouse_apap_*_he.{crop,zarr,ome.tiff}; do
        stem=$(basename "$path")
        stem=${stem%%_he.*}
        ok=1
        for suffix in "${MAPS[@]}"; do
            [[ -f $DATA_P/$stem$suffix ]] || ok=0
        done
        if [[ $ok == 1 ]]; then
            printf '%s_he\n' "$stem"
        fi
    done | sort -u
}

# OUT/predictions afresh: a link to every file of the data's predictions, nothing of an earlier run
# (no map made anew, no mark of a slide checked, no regenerated.tsv).
link_predictions() {
    local path
    rm -rf "$P"
    mkdir -p "$P"
    for path in "$DATA_P"/*; do
        ln -s "$path" "$P/$(basename "$path")"
    done
}

# Makes the maps of slide $1 (stem without the stain) which are off its grid anew in OUT/predictions,
# once per run; prints what is still off it or missing to stderr (the steps then fail).
regenerate() {
    local slide=$1 marker=$P/.checked_$1 stale name dir
    [[ $REGENERATE == none || -f $marker ]] && return 0
    stale=$(uv_py "$HELPERS/grids.py" --slides "$SLIDEVIZ_DATA" --predictions "$P" --slide "$slide") \
        || return 1
    for name in $stale; do
        case $name in
            lumen)
                log "  $slide: lumen mask anew (slide_lumen)"
                rm -f "$P/${slide}_he_lumen.npz"
                run_sim "$LIMIT" uv run --quiet --frozen --no-sync --project "$SLIDEVIZ_REPO" \
                    python "$HELPERS/slide_lumen.py" --repo "$SLIDEVIZ_REPO" --slides "$SLIDEVIZ_DATA" \
                    --slide "$slide" --out "$P/${slide}_he_lumen.npz" >&2 || return 1
                printf '%s\t%s\t%s\n' "$slide" lumen \
                    "scripts/e2e/slide_import/slide_lumen.py --slide $slide" >>"$P/regenerated.tsv"
                ;;
            lobules)
                log "  $slide: lobules anew (zonation_layers.py)"
                dir=$OUT/zonation/$slide
                rm -rf "$dir"
                run_sim "$LIMIT" uv run --quiet --frozen --no-sync --project "$SLIDEVIZ_REPO" python \
                    "$SLIDEVIZ_REPO/scripts/zonation_layers.py" --slides "$SLIDEVIZ_DATA" --out "$dir" \
                    --blocks "${slide}_" --workers 1 >&2 || return 1
                rm -f "$P/${slide}_cyp2e1_lobules.npz"
                cp "$dir/${slide}_cyp2e1_lobules.npz" "$P/" || return 1
                printf '%s\t%s\t%s\n' "$slide" lobules \
                    "scripts/zonation_layers.py --blocks ${slide}_ --workers 1" >>"$P/regenerated.tsv"
                ;;
        esac
    done
    stale=$(uv_py "$HELPERS/grids.py" --slides "$SLIDEVIZ_DATA" --predictions "$P" --slide "$slide") \
        || return 1
    if [[ -n $stale ]]; then
        echo "$slide: maps off the grid of the slide or missing: $stale" >&2
        return 1
    fi
    touch "$marker"
}

# Seconds of the `Elapsed (wall clock)` value (h:mm:ss or m:ss.ss) of a GNU time file, null without.
wall_seconds() {
    awk -F': ' '/Elapsed \(wall clock\)/ { n = split($2, t, ":"); s = 0;
        for (i = 1; i <= n; i++) s = s * 60 + t[i]; v = s }
        END { print (v == "" ? "null" : v) }' "$1" 2>/dev/null || echo null
}
# The peak resident set size in kB of a GNU time file, null without.
peak_kb() {
    awk -F': ' '/Maximum resident set size/ { v = $2 } END { print (v == "" ? "null" : v) }' "$1" \
        2>/dev/null || echo null
}

# Records the failure of step $2 of the case folder $1 in its failure.json: exit status $3, command
# $4 and the last lines of the file $5.
record_failure() {
    jq -n --arg step "$2" --argjson status "$3" --arg command "$4" \
        --arg tail "$(tail -20 "$5" 2>/dev/null)" \
        '{failed: {step: $step, status: $status, command: $command, tail: $tail}}' >"$1/failure.json"
}

# Runs step $2 of the case folder $1 (command after it) under GNU time; output in <step>.log, its
# times in <step>.time and a line of steps.jsonl. On failure the case's result.json records it and
# the status is returned.
step() {
    local dir=$1 name=$2 status=0
    shift 2
    log "  $name"
    run_sim "$LIMIT" /usr/bin/time -v -o "$dir/$name.time" "$@" >"$dir/$name.log" 2>&1 || status=$?
    jq -nc --arg step "$name" --argjson status "$status" \
        --argjson wall "$(wall_seconds "$dir/$name.time")" \
        --argjson peak_kb "$(peak_kb "$dir/$name.time")" \
        '{step: $step, status: $status, wall_s: $wall, peak_rss_kb: $peak_kb}' >>"$dir/steps.jsonl"
    if [[ $status != 0 ]]; then
        log "  $name failed (status $status)"
        tail -5 "$dir/$name.log" | sed 's/^/    /'
        record_failure "$dir" "$name" "$status" "$*" "$dir/$name.log"
    fi
    return "$status"
}

# The model/1 of the case folder $1 (id $2, polygons source $3) from its scene and polygons; the
# status of jq, or 1 without a polygons file. Called as a condition: no command stops it on error.
write_model() {
    local dir=$1 id=$2 src=$3 found polygons
    found=("$dir"/polygons/*.geojson)
    if [[ ${#found[@]} == 0 ]]; then
        echo "no polygons file in $dir/polygons" >&2
        return 1
    fi
    polygons=polygons/$(basename "${found[0]}")
    jq --arg id "$id" --arg src "$src" --arg polygons "$polygons" --slurpfile poly "$dir/$polygons" '
        ["portal_wall", "central_wall", "vessel_wall", "necrosis_border", "section_edge",
         "field_cut"] as $order
        | ([$poly[0].features[].properties | select(.kind == "edge") | .tag] | unique) as $tags
        | {
            version: "model/1",
            id: $id,
            dimension: 2,
            slide: .slide,
            sources: ([{id: $src, kind: "polygons", path: $polygons, units: {length: "um"}}]
                + [.maps[] | {id, kind: "raster", path: ("scene/" + .path),
                    units: {length: "px", um_per_px}, origin_um, value_unit: .units}
                    + (if .no_value == null then {} else {no_value} end)]),
            domain: {inside: $src},
            tissues: [{id: "necrotic", rule: {label: ($src + ".necrotic")}},
                {id: "surviving", rule: "rest"}],
            selections: [($order[] | select(. as $t | $tags | index($t))),
                    ($tags[] | select(. as $t | $order | index($t) | not))]
                | map({id: ., rule: {label: ($src + "." + .)}})
          }' "$dir/scene/scene.json" >"$dir/model.json"
}

# The counts of `voxstrata import`'s output and the store size, as JSON; jq's status (an output
# without the lines fails). Called as a condition: no command stops it on error.
import_counts() {
    local dir=$1 bytes
    bytes=$(du -sb "$dir/store" | cut -f1) || return 1
    jq -R -s --argjson store "$bytes" '
        def num: tonumber;
        split("\n") as $lines
        | {
            polygons: ($lines | map(capture("^  polygons (?<id>[^:]+): (?<areas>[0-9]+) areas \\((?<rings>[0-9]+) rings, (?<points>[0-9]+) points\\), (?<edge_chains>[0-9]+) edge chains \\((?<edge_points>[0-9]+) points\\)"))
                | first | .areas |= num | .rings |= num | .points |= num | .edge_chains |= num
                | .edge_points |= num),
            rasters: ($lines | map(capture("^  raster (?<id>[^:]+): (?<rows>[0-9]+) x (?<cols>[0-9]+) pixels of (?<um_per_px>[0-9.e+-]+) um"))
                | map(.rows |= num | .cols |= num | .um_per_px |= num)),
            cli_seconds: ($lines | map(capture("^time (?<s>[0-9.]+) s")) | first | .s | num),
            store_bytes: $store
          }' "$dir/import.log"
}

# The polygons file of the case folder $1 (empty without one: the step that reads it fails).
polygons_file() {
    local found=("$1"/polygons/*.geojson)
    printf '%s\n' "${found[0]-}"
}

# One case: case $1 (folder name), slide $2 (H&E stem), centre "ROW COL" $3 (empty: the section).
run_case() {
    local name=$1 he=$2 centre=$3 slide=${2%_he} animal dir src id file
    animal=${slide#mouse_apap_}
    dir=$OUT/cases/$name
    rm -rf "$dir"
    mkdir -p "$dir"
    if [[ -n $centre ]]; then src=field; id=slide_field_$animal; else src=section; id=slide_section_$animal; fi
    log "$name: $he${centre:+ at ($centre), 500 um}"
    local args=() failed=
    # shellcheck disable=SC2206 # centre is two numbers
    [[ -n $centre ]] && args=(--centre $centre --size-um 500)
    local start=$SECONDS
    if ! file=$(he_file "$slide"); then
        failed="no H&E slide ${slide}_he in $SLIDEVIZ_DATA"
    elif ! regenerate "$slide" 2>"$dir/regenerate.log"; then
        failed=$(tail -20 "$dir/regenerate.log")
    fi
    # the seconds of making the slide's maps anew (0 where they were made for an earlier case)
    echo "$((SECONDS - start))" >"$dir/regenerate.seconds"
    if [[ -n $failed ]]; then
        log "  failed: $failed"
        jq -n --arg tail "$failed" \
            '{failed: {step: "predictions", status: 1, command: "regenerate", tail: $tail}}' >"$dir/failure.json"
    elif step "$dir" inputs uv run --quiet --frozen --no-sync --project "$SLIDEVIZ_REPO" python \
            "$SLIDEVIZ_REPO/scripts/mesh_inputs.py" --he "$file" --lumen "$P/${slide}_he_lumen.npz" \
            --necrosis "$P/${slide}_he_necrosis.npz" --cyp2e1 "$P/${slide}_cyp2e1_readout.npz" \
            --lobules "$P/${slide}_cyp2e1_lobules.npz" "${args[@]}" --out "$dir/inputs" \
        && step "$dir" polygons "$PIXI" run --quiet --as-is --manifest-path "$SLIDEVIZ_REPO/mesh/pixi.toml" \
            python "$SLIDEVIZ_REPO/mesh/polygons.py" --inputs "$dir/inputs/${animal}_mesh_inputs.npz" \
            --tolerance-um 2 --variant follow --out "$dir/polygons" \
        && step "$dir" scene uv run --quiet --frozen --no-sync --project "$SLIDEVIZ_REPO" python \
            "$SLIDEVIZ_REPO/scripts/write_scene.py" --polygons "$(polygons_file "$dir")" \
            --size-um 5:20 --lobules "$P/${slide}_cyp2e1_lobules.npz" --slides "$SLIDEVIZ_DATA" \
            --cyp2e1 "$P/${slide}_cyp2e1_readout.npz" --necrosis "$P/${slide}_he_necrosis.npz" \
            --out "$dir/scene"; then
        log "  model"
        if ! write_model "$dir" "$id" "$src" 2>"$dir/model.log"; then
            log "  model failed"
            record_failure "$dir" model 1 "write_model $dir $id $src" "$dir/model.log"
        elif step "$dir" import "$VOXSTRATA" import "$dir/model.json" --out "$dir/store"; then
            if import_counts "$dir" >"$dir/counts.json" 2>"$dir/counts.log"; then
                log "  $(jq -c '.polygons' "$dir/counts.json"), store $(jq .store_bytes "$dir/counts.json") B"
            else
                log "  counts failed"
                rm -f "$dir/counts.json"
                record_failure "$dir" counts 1 "import_counts $dir" "$dir/counts.log"
            fi
        fi
    fi
    jq -n --arg case "$name" --arg slide "$he" --arg centre "$centre" \
        --argjson regenerate_s "$(cat "$dir/regenerate.seconds")" \
        --slurpfile steps <(cat "$dir/steps.jsonl" 2>/dev/null) \
        --slurpfile counts <(cat "$dir/counts.json" 2>/dev/null) \
        --slurpfile failure <(cat "$dir/failure.json" 2>/dev/null) \
        '{case: $case, slide: $slide, centre_rc: (if $centre == "" then null
            else $centre | split(" ") | map(tonumber) end), regenerate_s: $regenerate_s,
            steps: $steps}
         + ($counts[0] // {}) + ($failure[0] // {})' >"$dir/result.json"
}

mkdir -p "$OUT"
if [[ $BUILD == 1 ]]; then
    # shellcheck source=/dev/null
    source "$PETSC_ENV"
    (cd "$ROOT" && taskset -c "$PROC_CPUS" nice -n 10 cargo build --quiet --release -j 10 -p voxstrata)
fi
[[ -x $VOXSTRATA ]] || { echo "no $VOXSTRATA; build it or set BUILD=1" >&2; exit 1; }
if [[ -z ${SLIDES+x} ]]; then
    SLIDES=$(default_slides | tr '\n' ' ')
fi
link_predictions
log "slideviz $(git -C "$SLIDEVIZ_REPO" rev-parse --short HEAD), voxstrata $(git -C "$ROOT" rev-parse --short HEAD)"
log "OUT $OUT"
cases=()
if [[ -n $FIELD ]]; then
    read -r he row col <<<"$FIELD"
    name=${he%_he}
    run_case "field_${name#mouse_apap_}" "$he" "$row $col"
    cases+=("field_${name#mouse_apap_}")
fi
for he in $SLIDES; do
    name=${he%_he}
    run_case "${name#mouse_apap_}" "$he" ""
    cases+=("${name#mouse_apap_}")
done
for name in "${cases[@]}"; do
    cat "$OUT/cases/$name/result.json"
done | jq -s --arg slideviz "$(git -C "$SLIDEVIZ_REPO" rev-parse --short HEAD)" \
    --arg voxstrata "$(git -C "$ROOT" rev-parse --short HEAD)" --arg regenerate "$REGENERATE" \
    --rawfile regenerated <(cat "$P/regenerated.tsv" 2>/dev/null) '{
        slideviz: $slideviz, voxstrata: $voxstrata, regenerate: $regenerate,
        regenerated: ($regenerated | split("\n") | map(select(. != "") | split("\t")
            | {slide: .[0], map: .[1], command: .[2]})),
        cases: .}' >"$OUT/results.json"
log "done: $OUT/results.json ($(jq '[.cases[] | select(.failed)] | length' "$OUT/results.json") failed)"

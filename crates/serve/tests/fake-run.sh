#!/bin/bash
# A stand-in for `voxstrata run <study> --out <out>`: it writes a synthetic result/5 store into
# <out> with `written` 0, 1 and 2 of 2 output times, 200 ms apart, then exits with $FAKE_EXIT
# (default 0). With FAKE_REMOVE set it removes the store before it exits, as a run that fails
# and cleans up. With FAKE_HANG set it keeps running after the last output time, with FAKE_STALL
# set after the first (`written` 1 of 2). On SIGTERM it exits 143.
trap 'exit 143' TERM

[ "$1" = run ] || { echo "usage: run <study> --out <out>" >&2; exit 2; }
study=$2
[ "$3" = --out ] || { echo "usage: run <study> --out <out>" >&2; exit 2; }
out=$4
# The study file is a script of assignments: FAKE_EXIT, FAKE_REMOVE, FAKE_HANG and FAKE_STALL.
# shellcheck source=/dev/null # a test's own file, written at its run
[ -f "$study" ] && . "$study"
# This process leads its group: its id, for a test that checks that the group is gone.
echo $$ > "$out.pid"

echo "running $study into $out"
store="$out/result.zarr"
mkdir -p "$store"
for written in 0 1 2; do
    cat > "$store/zarr.json.tmp" <<JSON
{"zarr_format":3,"node_type":"group","attributes":{"voxstrata":{"contract":"result/5","grid":{"min_um":[0.0,0.0,0.0],"voxel_um":10.0,"dims":[4,4,4]},"times":[0.0,10.0],"fields":["c"],"properties":[],"mri_level":null,"written":$written}}}
JSON
    mv "$store/zarr.json.tmp" "$store/zarr.json"
    echo "written $written"
    if [ "$written" = 1 ] && [ -n "$FAKE_STALL" ]; then
        while true; do sleep 0.2 & wait $!; done
    fi
    sleep 0.2 &
    wait $!
done
if [ -n "$FAKE_HANG" ]; then
    while true; do sleep 0.2 & wait $!; done
fi
[ -z "$FAKE_REMOVE" ] || rm -rf "$store"
echo "finished"
exit "${FAKE_EXIT:-0}"

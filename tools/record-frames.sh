#!/usr/bin/env bash
# Records a few seconds of PNG frames of visualizations, hidden (see run-hidden.ps1), so that
# two builds, or two versions of a shader, can be compared frame by frame with
# compare-frames.py. `--record` is reproducible: two runs of one build give the same frames
# (within 1/255 on a few pixels for particles).
#
#   tools/record-frames.sh <out-dir> <song> <visualization>...
#
# Frames go to <out-dir>/<visualization>/frame_000001.png … Environment:
#   EXE    the build to run (default: target/release/rigim.exe)
#   SECS   seconds to record (default 3)
#   SIZE   the video's size (default 640x360)
#   EXTRA  more options for Rigim (for example: --tier low --visualizations some/copy)
# Needs Git Bash on Windows (the hidden desktop is a Windows trick).
set -u
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$1"; song="$2"; shift 2
mkdir -p "$out"
exe="$(cygpath -w "${EXE:-$root/target/release/rigim.exe}")"
out_w="$(cygpath -w "$(cd "$out" && pwd)")"
song_w="$(cygpath -w "$song")"
runner="$(cygpath -w "$root/tools/run-hidden.ps1")"
export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'
for viz in "$@"; do
  rm -rf "${out:?}/$viz"
  powershell -NoProfile -ExecutionPolicy Bypass -File "$runner" \
    -CommandLine "\"$exe\" --file \"$song_w\" --record \"$out_w\\$viz\" --seconds ${SECS:-3} --size ${SIZE:-640x360} --viz $viz ${EXTRA:-}" \
    -Output "$out_w\\$viz.txt" -TimeoutSeconds 300 > /dev/null
  # (The latency: now and then a run measures one frame more and its whole video comes out
  # a frame late, so it differs from another on every frame. Record it again.)
  echo "$viz: $(ls "$out/$viz" 2>/dev/null | wc -l) frames ($(grep -o 'readback latency: [0-9]*' "$out/$viz.txt" 2>/dev/null))"
done

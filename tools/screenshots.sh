#!/usr/bin/env bash
# Takes screenshots of visualizations, hidden (see run-hidden.ps1), to look at them without a
# screen; contact-sheet.py then puts them on one picture.
#
#   tools/screenshots.sh <out-dir> <song> <seconds>[,<seconds>...] [<visualization>...]
#
# Without names: every folder of visualizations/. Files are <out-dir>/<visualization>.png, or
# <visualization>-<seconds>.png for several times. A screenshot is taken at a wall-clock time:
# two runs do not show the same instant (use record-frames.sh to compare exactly).
# Environment: EXE (default target/release/rigim.exe), EXTRA (more options for Rigim).
# Needs Git Bash on Windows.
set -u
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$1"; song="$2"; at="$3"; shift 3
mkdir -p "$out"
names=("$@")
if [ ${#names[@]} -eq 0 ]; then
  for dir in "$root"/visualizations/*/; do names+=("$(basename "$dir")"); done
fi
exe="$(cygpath -w "${EXE:-$root/target/release/rigim.exe}")"
out_w="$(cygpath -w "$(cd "$out" && pwd)")"
song_w="$(cygpath -w "$song")"
runner="$(cygpath -w "$root/tools/run-hidden.ps1")"
export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'
for viz in "${names[@]}"; do
  powershell -NoProfile -ExecutionPolicy Bypass -File "$runner" \
    -CommandLine "\"$exe\" --file \"$song_w\" --mute --viz $viz --screenshot \"$out_w\\$viz.png\" --at $at ${EXTRA:-}" \
    -Output "$out_w\\$viz.txt" -TimeoutSeconds 120 > /dev/null
done
echo "$(ls "$out" | grep -c '\.png$') screenshots in $out"

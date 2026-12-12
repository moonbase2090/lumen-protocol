#!/usr/bin/env bash
# Recompute the verdict of every recorded 60 frames a second run from the logs kept in the
# branch, so the table in docs/proof/vector-fps-60.txt can be checked without a VM.
#
# usage: scripts/vector-fps-record.sh [RUNS_DIR]
#
# Prints one line per run directory (sender.csv, frames.csv, vm.txt): the run, the verdict
# of the current bars, the bars that failed, the redraw median, p95 and worst, and the
# host load the run started at. Exit status 0 always; it reports, it does not gate.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
runs=${1:-docs/proof/vector-fps-60}
cargo build --release -q -p lumen-vector --example vector_fps_verdict
verdict=target/release/examples/vector_fps_verdict
printf '%-40s %-5s %-28s %-9s %-9s %-9s %s\n' run verdict failed median p95 worst host_load_at_start
for d in $(ls -d "$runs"/run* | sort -t n -k 2 -V); do
  [ -f "$d/sender.csv" ] && [ -f "$d/frames.csv" ] || continue
  out=$("$verdict" "$d/sender.csv" "$d/frames.csv" 2>&1 || true)
  v=$(printf '%s\n' "$out" | tail -1)
  failed=$(printf '%s\n' "$out" | awk '$1 == "FAIL" && NF > 2 { $1 = ""; sub(/ +[0-9].*/, ""); sub(/^ +/, ""); printf "%s%s", sep, $0; sep = "," }')
  f() { printf '%s\n' "$out" | awk -v k="$1" 'index($0, k) { for (i = 1; i <= NF; i++) if ($i == "ms") { print $(i - 1) " ms"; exit } }'; }
  load=$(awk '/host at start/ { print $4 }' "$d/vm.txt" 2>/dev/null || true)
  printf '%-40s %-5s %-28s %-9s %-9s %-9s %s\n' "$(basename "$d")" "$v" "${failed:--}" "$(f 'redraw median')" "$(f 'redraw p95')" "$(f 'redraw worst')" "${load:--}"
done

#!/bin/sh
# A full-screen, ram-style load for measuring a terminal's frame times: on the alternate
# screen it repaints a table of bars and numbers at a fixed rate (60 frames a second), with
# a scrolling line under it, for DURATION seconds (default 60). The bytes of frame N are
# the same on every run. Frames are paced against a deadline, not by sleeping after each
# one, and when the program ends it says how many frames it wrote and the rate it reached,
# so runs can be compared by the load they actually offered: if the machine cannot write
# 60 frames a second the rate shown is lower and the run is not a 60 Hz run.
# If RAM_LOAD_REPORT names a file, the same line is also appended there.
# usage: ram-style-load.sh [DURATION]
duration=${1:-60}
frames=$((duration * 60))
hashes='############################################################'
# Nanoseconds since the epoch where `date` has %N (GNU); otherwise whole milliseconds are
# not available and frames are paced by a short sleep after each one.
case $(date +%s%N 2>/dev/null) in
  *N | '') exact=0 ;;
  *) exact=1 ;;
esac
now() { date +%s%N; }
printf '\033[?1049h\033[?25l'
i=0
if [ "$exact" = 1 ]; then
  begin=$(now)
  slice=16666667
else
  begin=0
  slice=0
fi
while [ "$i" -lt "$frames" ]; do
  printf '\033[H'
  r=0
  while [ "$r" -lt 24 ]; do
    fill=$(( (i * 3 + r * 7) % 60 ))
    colour=$(( 31 + (r + i / 30) % 6 ))
    printf "\\033[%sm%-6s %5d MB \\033[0m|%-60.${fill}s|\\033[K\\n" "$colour" "proc$r" $(( (i * 13 + r * 101) % 9999 )) "$hashes"
    r=$((r + 1))
  done
  printf '\033[0mlog %06d the quick brown fox jumps over the lazy dog\033[K\r\n' "$i"
  i=$((i + 1))
  if [ "$exact" = 1 ]; then
    due=$((begin + i * slice))
    left=$((due - $(now)))
    if [ "$left" -gt 0 ]; then
      sleep "0.$(printf '%09d' "$left")"
    fi
  else
    sleep 0.0166
  fi
done
if [ "$exact" = 1 ]; then
  spent=$(( $(now) - begin + 1 ))
  rate=$(( i * 1000000000 / spent ))
else
  spent=0
  rate=0
fi
printf '\033[?25h\033[?1049l'
line=$(printf 'ram-style-load: %d frames, offered rate %d per second (60 asked for)%s' "$i" "$rate" "$([ "$exact" = 1 ] || echo ' (rate not measured: no nanosecond clock)')")
printf '%s\n' "$line"
if [ -n "$RAM_LOAD_REPORT" ]; then
  printf '%s\n' "$line" >> "$RAM_LOAD_REPORT"
fi

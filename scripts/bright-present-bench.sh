#!/bin/bash
# Bright on macOS: GPU present against softbuffer, with vsync on and off.
#
#   scripts/bright-present-bench.sh [PATH-TO-Bright.app-OR-BINARY] [OUTPUT-FOLDER]
#
# For vsync on and then off it opens six windows in turn, in the order cpu, gpu,
# gpu, cpu, cpu, gpu, each 1000x700 for 15 s, running a loop that redraws the
# whole screen, with the frame log on. Then it prints one table and keeps every
# log in the output folder.
#
# It needs no sudo and changes nothing outside the output folder: each run gets
# a HOME there, so Bright's settings and window state land there too. Leave the
# machine alone while it runs (about 4 minutes). RUN_SECONDS=N changes the
# length of each window run.
#
# It exits 1 if any run fails: Bright exited with an error, a run logged fewer
# than MIN_FRAMES frames (default 20), or a GPU run fell back to softbuffer at
# the start or part way. Failed runs are listed in failed.txt and left out of
# the table.
set -u

app="${1:-/Applications/Bright.app}"
if [ -d "$app" ]; then bin="$app/Contents/MacOS/bright"; else bin="$app"; fi
[ -x "$bin" ] || { echo "bright-present-bench: no Bright binary at $bin" >&2; exit 2; }

out="${2:-./bright-present-bench-$(date +%Y%m%d-%H%M%S)}"
mkdir -p "$out/runs" || exit 2
out="$(cd "$out" && pwd)"
: > "$out/runs.txt"
RUN_SECONDS="${RUN_SECONDS:-15}"
SKIP=10
# A run with fewer frames than this after the first SKIP is a failed run.
MIN_FRAMES="${MIN_FRAMES:-20}"

{
  echo "date: $(date)"
  echo "binary: $bin"
  echo "binary_sha256: $(shasum -a 256 "$bin" | cut -d' ' -f1)"
  echo "macos: $(sw_vers -productVersion) ($(sw_vers -buildVersion))"
  echo "chip: $(sysctl -n machdep.cpu.brand_string 2>/dev/null)"
  /usr/sbin/system_profiler SPDisplaysDataType 2>/dev/null | grep -E "Chipset Model|Resolution|Refresh|Metal"
} > "$out/system.txt" 2>&1

# One launch: start Bright, time the launch to the first logged redraw, sample
# memory, and wait for the window to close itself. Writes KEY=VALUE lines.
launch="$out/launch.pl"
cat > "$launch" <<'PL'
use strict; use warnings; use Time::HiRes qw(time sleep);
my ($log, $meta, $err, $secs, @cmd) = @ARGV;
my $t0 = time;
my $pid = fork();
die "fork: $!" unless defined $pid;
if (!$pid) {
  open(STDOUT, '>', '/dev/null'); open(STDERR, '>', $err) or die;
  exec @cmd or die "exec: $!";
}
my ($startup, $rss_max, $foot_kb, $alive) = ('', 0, '', 1);
my $deadline = $t0 + $secs + 20;
while (time < $deadline) {
  if (waitpid($pid, 1) == $pid) { $alive = 0; last; }
  if ($startup eq '' && -s $log) {
    open(my $f, '<', $log); my $n = 0; $n++ while <$f>; close $f;
    $startup = sprintf("%.0f", (time - $t0) * 1000) if $n >= 2;
  }
  if ($startup ne '') {
    my $rss = `ps -o rss= -p $pid 2>/dev/null`; $rss =~ s/\s//g;
    $rss_max = $rss if $rss =~ /^\d+$/ && $rss > $rss_max;
    if ($foot_kb eq '' && time - $t0 >= 8) {
      my $fp = `/usr/bin/footprint -p $pid 2>/dev/null`;
      if ($fp =~ /Footprint:\s*([\d.]+)\s*(KB|MB|GB)/) {
        my %m = (KB => 1, MB => 1024, GB => 1048576);
        $foot_kb = sprintf("%.0f", $1 * $m{$2});
      }
    }
  }
  sleep(0.01);
}
my $code = '';
if ($alive) { kill 'KILL', $pid; waitpid($pid, 0); $code = 'killed'; } else { $code = $? >> 8; }
open(my $m, '>', $meta) or die;
print $m "startup_ms=$startup\nrss_max_kb=$rss_max\nfootprint_kb=$foot_kb\nexit=$code\n";
close $m;
PL

TUI='while :; do printf "\033[H"; i=0; while [ $i -lt 60 ]; do printf "row %02d \033[7mstatus\033[0m  the quick brown fox jumps over the lazy dog 0123456789\033[K\r\n" $i; i=$((i+1)); done; done'

for vs in on off; do
  n=0
  for p in cpu gpu gpu cpu cpu gpu; do
    n=$((n+1))
    name="vsync-$vs-run$n-$p"
    echo "$name" >> "$out/runs.txt"
    home="$out/home-$name"
    mkdir -p "$home/.config/lumen"
    if [ "$vs" = on ]; then echo "vsync = true" ; else echo "vsync = false"; fi > "$home/.config/lumen/settings.toml"
    echo "window: vsync=$vs run $n/6 present=$p (${RUN_SECONDS}s)"
    HOME="$home" BRIGHT_PRESENT="$p" LUMEN_FRAME_LOG="$out/runs/$name.csv" \
      perl "$launch" "$out/runs/$name.csv" "$out/runs/$name.meta" "$out/runs/$name.err" "$RUN_SECONDS" \
      "$bin" --size 1000x700 --exit-after $((RUN_SECONDS * 1000)) -- sh -c "$TUI"
    sleep 1
  done
done

# pct FILE P: nearest-rank percentile of a one-column file.
pct() { sort -n "$1" | awk -v p="$2" '{a[NR]=$1} END{ if(NR==0){print "";exit} k=int(p*NR+0.999999); if(k<1)k=1; if(k>NR)k=NR; printf "%.2f", a[k] }'; }

rows="$out/rows.tsv"; : > "$rows"
failed="$out/failed.txt"; : > "$failed"
fail() { echo "$1: $2" | tee -a "$failed" >&2; }
while read -r name; do
  csv="$out/runs/$name.csv"
  vs="$(echo "$name" | cut -d- -f2)"; p="${name##*-}"
  meta="$out/runs/$name.meta"; err="$out/runs/$name.err"
  code="$(sed -n 's/^exit=//p' "$meta" 2>/dev/null)"
  if [ "$code" != 0 ]; then fail "$name" "Bright exited ${code:-without a record}, see $err"; continue; fi
  if grep -q "presenting through the GPU" "$err" 2>/dev/null; then
    actual="gpu:$(sed -n 's/.*presenting through the GPU on .*(\([A-Za-z]*\))$/\1/p' "$err" | head -1)"
  else
    actual=cpu
  fi
  # A GPU run that fell back, at the start or part way, is not a GPU result.
  if [ "$p" = gpu ] && { [ "$actual" = cpu ] || grep -q "presenting through softbuffer" "$err"; }; then
    fail "$name" "GPU present fell back to softbuffer, see $err"; continue
  fi
  tmp="$out/runs/$name.tmp"
  awk -F, -v skip="$SKIP" 'NR>1 && NR-1>skip {print $1 "," ($2+$3+$4) "," ($3+$4)}' "$csv" > "$tmp" 2>/dev/null
  frames="$(wc -l < "$tmp" | tr -d ' ')"
  if [ "$frames" -lt "$MIN_FRAMES" ]; then fail "$name" "too few frames ($frames), see $err"; rm -f "$tmp"; continue; fi
  fps="$(awk -F, 'NR==1{t0=$1} {t1=$1; n=NR} END{ if(t1>t0) printf "%.1f", (n-1)*1000/(t1-t0) }' "$tmp")"
  cut -d, -f2 "$tmp" > "$tmp.tot"; cut -d, -f3 "$tmp" > "$tmp.out"
  awk -F, 'NR>1{print $1-prev} {prev=$1}' "$tmp" > "$tmp.gap"
  startup="$(sed -n 's/^startup_ms=//p' "$meta")"
  rss="$(sed -n 's/^rss_max_kb=//p' "$meta")"; foot="$(sed -n 's/^footprint_kb=//p' "$meta")"
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$vs" "$p" "$actual" "$fps" \
    "$(pct "$tmp.tot" 0.5)" "$(pct "$tmp.tot" 0.95)" "$(pct "$tmp.out" 0.5)" "$(pct "$tmp.gap" 0.95)" \
    "${startup:-}" "$(awk -v k="${rss:-0}" 'BEGIN{ if(k>0) printf "%.0f", k/1024 }')" \
    "$(awk -v k="${foot:-0}" 'BEGIN{ if(k>0) printf "%.0f", k/1024 }')" >> "$rows"
  rm -f "$tmp" "$tmp.tot" "$tmp.out" "$tmp.gap"
done < "$out/runs.txt"

summary="$out/summary.txt"
{
  echo "Bright present bench, $(date)"
  echo
  echo "Window runs: 1000x700, ${RUN_SECONDS} s each, first $SKIP frames dropped. Median of the runs per row; times in ms."
  echo "frame = draw + convert + present; output = convert + present (softbuffer's 0RGB copy, or the GPU upload and copy);"
  echo "gap p95 = 95th percentile time between redraws."
  echo
  printf '%-5s %-4s %-12s %4s %7s %9s %9s %10s %8s %10s %7s %7s\n' vsync path actual runs fps frame-med frame-p95 output-med gap-p95 startup-ms rss-MB foot-MB
  sort -t"$(printf '\t')" -k1,1r -k2,2 "$rows" | awk -F'\t' '
    function med(arr, n,   i, j, t, b) { for(i=1;i<=n;i++) b[i]=arr[i]; for(i=2;i<=n;i++){t=b[i]; for(j=i-1;j>=1 && b[j]>t;j--) b[j+1]=b[j]; b[j+1]=t}
      if(n==0) return ""; if(n%2) return b[(n+1)/2]; return (b[n/2]+b[n/2+1])/2 }
    { key=$1 SUBSEP $2; if(!(key in seen)){seen[key]=1; order[++k]=key; vs[key]=$1; pa[key]=$2}
      c[key]++; if (act[key]=="" || act[key]==$3) act[key]=$3; else act[key]="MIXED"
      for(f=4;f<=11;f++) if($f!="") m[key,f,++cnt[key,f]]=$f }
    END { for(i=1;i<=k;i++){ key=order[i]
        for(f=4;f<=11;f++){ n=cnt[key,f]; delete a; for(j=1;j<=n;j++) a[j]=m[key,f,j]; v[f]=(n? med(a,n) : 0) }
        printf "%-5s %-4s %-12s %4d %7.1f %9.2f %9.2f %10.2f %8.2f %10.0f %7.0f %7.0f\n", vs[key], pa[key], act[key], c[key], v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11] } }'
  echo
  echo "Logs: $out (runs/ holds each window's frame log, stderr and memory samples; system.txt the machine)"
  if [ -s "$failed" ]; then
    echo
    echo "FAILED: $(wc -l < "$failed" | tr -d ' ') of $(wc -l < "$out/runs.txt" | tr -d ' ') runs (see failed.txt); the table leaves them out."
  fi
} | tee "$summary"
rm -f "$launch" "$rows"
# Every run must have counted: a failed launch, a short run or a fallback fails the bench.
[ ! -s "$failed" ]

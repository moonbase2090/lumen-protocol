#!/usr/bin/env bash
# The 60 frames a second capture, in a throwaway macOS VM: clone, run, delete.
#
# usage: scripts/vector-fps-vm.sh OUT_DIR [SECONDS]
#
# Builds lumen-term (release, shipped features, window), the sender and the verdict on
# this host, copies them into a fresh clone of the clean macOS image, starts the window in
# the VM's logged-in GUI session with LUMEN_FRAME_LOG set and the sender as its program,
# copies the sender's log and the frame log back to OUT_DIR, runs the verdict on them, and
# stops and deletes the clone. The VM's own report (macOS version, cores) goes to
# OUT_DIR/vm.txt so the numbers say what they were measured on.
#
# At most two macOS VMs run at once on this host: it refuses to start a third. Needs tart,
# sshpass and the image below; the guest's login is the image's own.
set -euo pipefail

out=${1:?usage: vector-fps-vm.sh OUT_DIR [SECONDS]}
seconds=${2:-30}
image=${VECTOR_FPS_IMAGE:-ghcr.io/cirruslabs/macos-tahoe-vanilla@sha256:eeec54bfe1f076e27786c5d92b89187a05b1d109b5071eb2dcdf02d596e34640}
name="vector-fps-$(date +%Y%m%d%H%M%S)"
mkdir -p "$out"

running=$(tart list | awk '$1 == "local" && $NF == "running"' | wc -l | tr -d ' ')
if [ "$running" -ge 2 ]; then
  echo "vector-fps-vm: $running VMs already running; wait for a free slot" >&2
  exit 3
fi

# Do not start on a busy host: wait, up to ten minutes, for the one and five minute load
# averages to fall under HOST_LOAD_MAX (default 6 on this host's 18 cores). The wait and the
# loads it saw go in the report; a run that starts anyway says so there.
host_gate=1
for _ in $(seq 1 60); do
  read -r l1 l5 < <(uptime | sed 's/.*load averages*: //' | awk '{print $1, $2}')
  if awk -v a="$l1" -v b="$l5" -v m="${HOST_LOAD_MAX:-6}" 'BEGIN { exit !(a < m && b < m) }'; then host_gate=0; break; fi
  sleep 10
done

repo=$(git rev-parse --show-toplevel)
(
  cd "$repo"
  cargo build --release -p lumen-term --features window
  cargo build --release -p lumen-vector --example vector_fps_send --example vector_fps_verdict
)
bin="$repo/target/release"

cleanup() {
  tart stop "$name" >/dev/null 2>&1 || true
  tart delete "$name" >/dev/null 2>&1 || true
}
trap cleanup EXIT

tart clone "$image" "$name"
tart set "$name" --cpu 4 --memory 8192
CI=1 tart run --no-graphics "$name" >/dev/null 2>&1 &
for _ in $(seq 1 60); do
  ip=$(tart ip "$name" 2>/dev/null || true)
  [ -n "$ip" ] && break
  sleep 5
done
[ -n "${ip:-}" ] || { echo "vector-fps-vm: the VM did not get an address" >&2; exit 1; }

ssh_opts=(-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o PubkeyAuthentication=no -o NumberOfPasswordPrompts=1 -o ConnectTimeout=10)
# The guest answers a login now and then with "permission denied" while it settles, so
# every call is tried a few times.
retry() { for _ in 1 2 3 4 5 6; do "$@" && return 0; sleep 4; done; return 1; }
guest() { retry sshpass -p admin ssh "${ssh_opts[@]}" "admin@$ip" "$@"; }
guest_scp() { retry sshpass -p admin scp "${ssh_opts[@]}" "$@"; }
ready=0
for _ in $(seq 1 40); do
  if guest true 2>/dev/null; then ready=1; break; fi
  sleep 5
done
[ "$ready" = 1 ] || { echo "vector-fps-vm: ssh to the guest never worked" >&2; exit 1; }

guest_scp "$bin/lumen-term" "$bin/examples/vector_fps_send" "admin@$ip:/tmp/"
guest 'sw_vers; sysctl -n machdep.cpu.brand_string hw.ncpu hw.memsize; uname -m' >"$out/vm.txt"

# A fresh clone is busy for a while after it logs in (indexing, update checks). Switch what
# can be switched off and let it settle, so a stall in the run is the program's and not the
# guest's housekeeping; the guest's load before and after goes in the report.
guest 'sudo mdutil -a -i off >/dev/null 2>&1; sudo defaults write /Library/Preferences/com.apple.SoftwareUpdate AutomaticCheckEnabled -bool false; true'
sleep "${SETTLE:-120}"
{ echo "host load gate met: $([ "$host_gate" = 0 ] && echo yes || echo no) (limit ${HOST_LOAD_MAX:-6})"; echo "host at start: $(uptime | sed 's/.*load averages*: //') (one, five, fifteen minute load); $(sysctl -n hw.ncpu) host cores"; echo "running VMs at start: $(tart list | awk '$1 == "local" && $NF == "running"' | wc -l | tr -d ' ')"; guest 'top -l 2 -n 0 | grep -E "^CPU usage" | tail -1; uptime'; } >>"$out/vm.txt"

# The sender starts WARM seconds (default 5) after the window, so the window's own first
# frames (its start-up, the display system's first presents) are over before the chart's
# first put, as they are when an app is started inside a running terminal.
# The window must come up in the logged-in GUI session, so it is started through launchctl
# in that user's domain, not from the SSH session; no SSH variables reach the program.
size=1280x800
guest "rm -f /tmp/frames.csv /tmp/sender.csv; \
  sudo launchctl asuser \$(id -u admin) env -i HOME=\$HOME PATH=/usr/bin:/bin \
    LUMEN_FRAME_LOG=/tmp/frames.csv \
    /tmp/lumen-term --size $size --exit-after $(( (seconds + 8 + ${WARM:-5}) * 1000 )) -- \
    /bin/sh -c 'sleep ${WARM:-5}; exec /tmp/vector_fps_send --seconds $seconds --log /tmp/sender.csv' \
  >/tmp/lumen-term.out 2>&1 &"
sleep $((seconds + 12 + ${WARM:-5}))
for f in frames.csv sender.csv lumen-term.out; do
  guest_scp "admin@$ip:/tmp/$f" "$out/" || echo "vector-fps-vm: could not copy $f" >&2
done

{ echo "host at end: $(uptime | sed 's/.*load averages*: //')"; echo "after the run:"; guest 'top -l 2 -n 0 | grep -E "^CPU usage" | tail -1' || true; echo "running VMs at end: $(tart list | awk '$1 == "local" && $NF == "running"' | wc -l | tr -d ' ')"; } >>"$out/vm.txt"

status=0
"$bin/examples/vector_fps_verdict" "$out/sender.csv" "$out/frames.csv" | tee "$out/verdict.txt" || status=$?
echo "vector-fps-vm: verdict exit $status; VM $name deleted on exit"
exit "$status"

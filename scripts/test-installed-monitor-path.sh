#!/usr/bin/env bash
# Exercise PATH from inside a PTY in the actual installed Bright executable.
set -euo pipefail
if [[ $# != 2 ]]; then
  echo "usage: test-installed-monitor-path.sh BRIGHT MONITOR_DIR" >&2
  exit 2
fi
bright="$1"
apps="$(cd "$2" && pwd -P)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
scratch="$(cd "$scratch" && pwd -P)"
mkdir "$scratch/home"
HOME="$scratch/home" PATH=/usr/bin:/bin "$bright" --snapshot "$scratch/frame.png" \
  -- /bin/sh -c 'for app in ram disk tokens; do command -v "$app" || exit 1; done > "$1"' sh "$scratch/paths"
printf '%s\n' "$apps/ram" "$apps/disk" "$apps/tokens" | diff - "$scratch/paths"
echo "the Bright PTY found all three installed monitors"

# Confirm that the packaged dashboard works before the user's first session.
env -u CODEX_HOME -u TOKENS_SESSION_LOG HOME="$scratch/home" "$apps/tokens" --snapshot > "$scratch/empty"
grep -Fq 'No local session log found.' "$scratch/empty"
grep -Fq 'tokens <path>' "$scratch/empty"

printf '%s\n' '{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":200,"output_tokens":50,"total_tokens":250},"model_context_window":1000}}}' > "$scratch/session.jsonl"
HOME="$scratch/home" TOKENS_SESSION_LOG="$scratch/session.jsonl" "$apps/tokens" --snapshot > "$scratch/following"
grep -Fq 'FOLLOWING LOG' "$scratch/following"
echo "packaged tokens showed guidance without a log and followed the selected session log"

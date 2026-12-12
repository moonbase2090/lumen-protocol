#!/usr/bin/env bash
# Build only the committed Lunatui revision and its locked dependencies.
set -euo pipefail
if [[ $# != 1 ]]; then
  echo "usage: build-monitor-apps.sh OUTPUT_DIR" >&2
  exit 2
fi
root="$(cd "$(dirname "$0")/.." && pwd)"
revision="$(cat "$root/packaging/lunatui-revision")"
[[ "$revision" =~ ^[0-9a-f]{40}$ ]] || { echo "invalid Lunatui revision" >&2; exit 1; }
mkdir -p "$1"
dest="$(cd "$1" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
git clone --quiet --filter=blob:none --no-checkout --single-branch --branch main \
  https://github.com/moonbase2090/lunatui.git "$work/source"
cd "$work/source"
git merge-base --is-ancestor "$revision" origin/main || {
  echo "pinned revision is missing from Lunatui main" >&2
  exit 1
}
git checkout --quiet --detach "$revision"
cargo build --locked --release --target-dir "$work/target" \
  -p lunatui-ram -p lunatui-disk -p lunatui-tokens-demo --bin ram --bin disk --bin tokens
# Windows executables end in .exe.
exe=""
[[ -f "$work/target/release/ram.exe" ]] && exe=".exe"
for app in ram disk tokens; do
  install -m 755 "$work/target/release/$app$exe" "$dest/$app$exe"
done
mkdir -p "$dest/notices"
install -m 644 LICENSE NOTICE lunatui-fonts/fonts/licenses/*.txt "$dest/notices/"
for crate in lunatui-core lunatui-theme; do
  install -m 644 "$crate/THIRD-PARTY-NOTICES.md" "$dest/notices/$crate-notices.md"
done
# Git Bash on Windows has sha256sum but no shasum.
sha256() { if command -v shasum >/dev/null; then shasum -a 256 "$@"; else sha256sum "$@"; fi; }
(cd "$dest" && sha256 "ram$exe" "disk$exe" "tokens$exe" > SHA256SUMS)
git rev-parse HEAD > "$dest/revision"

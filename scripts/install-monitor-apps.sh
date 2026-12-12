#!/usr/bin/env bash
# Check the build receipt before copying code into either package.
set -euo pipefail
if [[ $# != 3 ]]; then
  echo "usage: install-monitor-apps.sh BUILD_DIR EXECUTABLE_DIR NOTICE_DIR" >&2
  exit 2
fi
root="$(cd "$(dirname "$0")/.." && pwd)"
build="$1"
bin="$2"
notices="$3"
cmp "$root/packaging/lunatui-revision" "$build/revision" || {
  echo "monitor apps were not built at the pinned Lunatui revision" >&2
  exit 1
}
apps=(ram disk tokens)
for app in "${apps[@]}"; do
  [[ -f "$build/$app" && -x "$build/$app" && ! -L "$build/$app" ]] || {
    echo "missing monitor executable: $app" >&2
    exit 1
  }
done
(cd "$build" && shasum -a 256 "${apps[@]}") | cmp - "$build/SHA256SUMS"
mkdir -p "$bin" "$notices"
for app in "${apps[@]}"; do
  install -m 755 "$build/$app" "$bin/$app"
done
install -m 644 "$build/revision" "$build/notices/LICENSE" "$build/notices/NOTICE" \
  "$build/notices/"*.txt "$build/notices/"*-notices.md "$notices/"

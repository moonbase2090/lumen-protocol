#!/usr/bin/env bash
# Package-shape tests use stand-in executables. Runtime proof uses real builds.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
source_dir="$WORK/bin"
mkdir -p "$source_dir"
for name in lumen-term lumen-decoder-worker lumen-holder; do
  printf '#!/bin/sh\nexit 0\n' >"$source_dir/$name"
  chmod 755 "$source_dir/$name"
done

make_monitor_set() {
  local app
  local dir="$1/monitor-apps"
  mkdir -p "$dir/notices"
  for app in ram disk tokens; do
    cp "$1/lumen-holder" "$dir/$app"
  done
  cp "$ROOT/packaging/lunatui-revision" "$dir/revision"
  (cd "$dir" && shasum -a 256 ram disk tokens > SHA256SUMS)
  touch "$dir/notices/"{LICENSE,NOTICE,font.txt,core-notices.md}
}
make_monitor_set "$source_dir"

mac_root="$WORK/mac"
"$ROOT/scripts/package-bright-macos.sh" "$source_dir" "$mac_root" >/dev/null
app="$mac_root/Bright.app"
for name in bright lumen-decoder-worker lumen-holder; do
  test -x "$app/Contents/MacOS/$name"
  test ! -L "$app/Contents/MacOS/$name"
done
plist="$app/Contents/Info.plist"
grep -q '<string>Bright</string>' "$plist"
grep -q '<string>bright</string>' "$plist"
grep -q '<string>app.brightterm.Bright</string>' "$plist"
# The bundle carries its app icon, and Info.plist names it, so the Dock,
# Finder and the disk image show it.
icon="$app/Contents/Resources/Bright.icns"
if [[ ! -f "$icon" || -L "$icon" || ! -s "$icon" ]]; then
  echo "test-bright-packaging: Bright.app has no app icon" >&2
  exit 1
fi
cmp -s "$icon" "$ROOT/packaging/macos/Bright.icns" || {
  echo "test-bright-packaging: the bundled app icon is not packaging/macos/Bright.icns" >&2
  exit 1
}
python3 - "$plist" <<'PYTHON'
import plistlib
import re
import sys

with open(sys.argv[1], "rb") as bundle:
    info = plistlib.load(bundle)
assert re.fullmatch(r"[0-9]+(?:\.[0-9]+){2}", info["CFBundleShortVersionString"])
assert re.fullmatch(r"[0-9]+(?:\.[0-9]+){0,2}", info["CFBundleVersion"])
assert info.get("CFBundleIconFile") in ("Bright", "Bright.icns"), "CFBundleIconFile does not name the app icon"
PYTHON

if [[ "$(uname -s)" == Darwin ]]; then
  # Mach-O stand-ins: the linker signs them ad hoc, as it signs the release
  # binaries, and a bundle left with only that signature does not verify.
  macho="$WORK/macho"
  mkdir -p "$macho"
  printf 'int main(void) { return 0; }\n' >"$WORK/main.c"
  for name in lumen-term lumen-decoder-worker lumen-holder; do
    cc -o "$macho/$name" "$WORK/main.c"
  done
  make_monitor_set "$macho"
  "$ROOT/scripts/package-bright-macos.sh" "$macho" "$WORK/signed" >/dev/null 2>&1
  signed="$WORK/signed/Bright.app"
  codesign --verify --deep --strict "$signed" || {
    echo "test-bright-packaging: the packaged bundle's signature does not verify" >&2
    exit 1
  }
  identifier() { codesign -dv "$1" 2>&1 | sed -n 's/^Identifier=//p'; }
  test "$(identifier "$signed")" = app.brightterm.Bright
  test "$(identifier "$signed/Contents/MacOS/lumen-decoder-worker")" = app.brightterm.Bright.decoder
  test "$(identifier "$signed/Contents/MacOS/lumen-holder")" = app.brightterm.Bright.holder
  for app_name in ram disk tokens; do
    test "$(identifier "$signed/Contents/Helpers/$app_name")" = "app.brightterm.Bright.$app_name"
  done
  if [[ ! -s "$signed/Contents/Resources/Bright.icns" ]]; then
    echo "test-bright-packaging: the signed bundle has no app icon" >&2
    exit 1
  fi
  # The signature seals Info.plist: a change after signing must fail the check.
  printf '\n' >>"$signed/Contents/Info.plist"
  if codesign --verify --deep --strict "$signed" 2>/dev/null; then
    echo "test-bright-packaging: a bundle changed after signing still verified" >&2
    exit 1
  fi
fi

linux_root="$WORK/linux"
"$ROOT/scripts/package-bright-linux.sh" "$source_dir" "$linux_root" test-arch >/dev/null
package="$linux_root/bright-linux-test-arch"
for name in bright lumen-decoder-worker lumen-holder; do
  test -x "$package/bin/$name"
  test ! -L "$package/bin/$name"
done
for monitor in ram disk tokens; do
  test -x "$app/Contents/Helpers/$monitor"
  test -x "$package/libexec/bright/$monitor"
  cmp "$source_dir/monitor-apps/$monitor" "$package/libexec/bright/$monitor"
done
cmp "$ROOT/packaging/lunatui-revision" "$package/share/bright/lunatui/revision"
desktop="$package/share/applications/app.brightterm.Bright.desktop"
grep -qx 'Name=Bright' "$desktop"
grep -qx 'Comment=The Lumen reference terminal' "$desktop"
grep -qx 'Exec=bright' "$desktop"
grep -qx 'StartupWMClass=Bright' "$desktop"
cmp "$ROOT/LICENSE-MIT" "$package/LICENSE-MIT"
cmp "$ROOT/LICENSE-APACHE" "$package/LICENSE-APACHE"
grep -q 'bin/bright' "$package/README.txt"

# The archive keeps the executable bits and the layout, and its checksum holds.
archive_dir="$WORK/archive"
archive="$("$ROOT/scripts/archive-bright-linux.sh" "$package" "$archive_dir" 0.1.0 test_arch)"
test "$archive" = "$archive_dir/bright-0.1.0-linux-test_arch.tar.gz"
(
  cd "$archive_dir"
  if command -v sha256sum >/dev/null; then
    sha256sum -c bright-0.1.0-linux-test_arch.tar.gz.sha256 >/dev/null
  else
    shasum -a 256 -c bright-0.1.0-linux-test_arch.tar.gz.sha256 >/dev/null
  fi
)
unpacked="$WORK/unpacked"
mkdir "$unpacked"
tar -C "$unpacked" -xzf "$archive"
top="$unpacked/bright-linux-test-arch"
for path in bin/bright bin/lumen-decoder-worker bin/lumen-holder libexec/bright/ram libexec/bright/disk libexec/bright/tokens; do
  test -x "$top/$path"
done
test ! -x "$top/share/applications/app.brightterm.Bright.desktop"
cmp "$source_dir/lumen-term" "$top/bin/bright"
python3 - "$archive" <<'PY' || { echo "test-bright-packaging: archive owner is not root or a bit is lost" >&2; exit 1; }
import sys, tarfile
with tarfile.open(sys.argv[1]) as t:
    members = t.getmembers()
    assert members and all(m.uid == 0 and m.gid == 0 for m in members)
    assert {m.name: m.mode & 0o777 for m in members}["bright-linux-test-arch/bin/bright"] == 0o755
PY
for bad in "$WORK/archive-bad-1:../x:test_arch" "$WORK/archive-bad-2:0.1.0:../x" "$WORK/archive-bad-3:v0.1.0:test_arch"; do
  IFS=: read -r out version arch <<<"$bad"
  if "$ROOT/scripts/archive-bright-linux.sh" "$package" "$out" "$version" "$arch" >/dev/null 2>&1; then
    echo "test-bright-packaging: archive accepted version $version arch $arch" >&2
    exit 1
  fi
done
if "$ROOT/scripts/archive-bright-linux.sh" "$WORK/missing" "$WORK/archive-bad-4" 0.1.0 test_arch >/dev/null 2>&1; then
  echo "test-bright-packaging: archive accepted a missing package" >&2
  exit 1
fi

if "$ROOT/scripts/package-bright-macos.sh" "$WORK/missing" "$WORK/nope" >/dev/null 2>&1; then
  echo "test-bright-packaging: missing binaries passed" >&2
  exit 1
fi
if "$ROOT/scripts/package-bright-linux.sh" "$source_dir" "$WORK/nope" ../outside >/dev/null 2>&1; then
  echo "test-bright-packaging: unsafe architecture passed" >&2
  exit 1
fi
reject_both() {
  for platform in macos linux; do
    if "$ROOT/scripts/package-bright-$platform.sh" "$source_dir" "$WORK/refuse" >/dev/null 2>&1; then
      echo "test-bright-packaging: $platform accepted $1" >&2
      exit 1
    fi
  done
}

printf '%040d\n' 0 >"$source_dir/monitor-apps/revision"
reject_both "wrong Lunatui revision"
cp "$ROOT/packaging/lunatui-revision" "$source_dir/monitor-apps/revision"
printf 'changed' >>"$source_dir/monitor-apps/disk"
reject_both "wrong executable digest"
make_monitor_set "$source_dir"
for monitor in ram disk tokens; do
  mv "$source_dir/monitor-apps/$monitor" "$WORK/$monitor"
  reject_both "missing $monitor"
  mv "$WORK/$monitor" "$source_dir/monitor-apps/$monitor"
done
echo "test-bright-packaging: ok"

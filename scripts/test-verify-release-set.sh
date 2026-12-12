#!/usr/bin/env bash
# Tests for verify-release-set.sh, on stand-in files. The passing case shows
# the verifier is not refusing everything.
set -euo pipefail

VERIFY="$(cd "$(dirname "$0")" && pwd)/verify-release-set.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
FAILED=0

set_up() {
  local monitor
  local contents="$WORK/$1/Bright.app/Contents"
  mkdir -p "$contents/MacOS" "$contents/Helpers" "$contents/Resources/lunatui"
  cp "$(dirname "$VERIFY")/../packaging/lunatui-revision" "$contents/Resources/lunatui/revision"
  for monitor in ram disk tokens; do
    touch "$contents/Helpers/$monitor"
    chmod +x "$contents/Helpers/$monitor"
  done
  cp "$(dirname "$VERIFY")/../packaging/macos/Bright.icns" "$contents/Resources/Bright.icns"
  cat >"$contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "https://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleDisplayName</key><string>Bright</string>
<key>CFBundleName</key><string>Bright</string>
<key>CFBundleExecutable</key><string>bright</string>
<key>CFBundleIconFile</key><string>Bright</string>
<key>CFBundleIdentifier</key><string>app.brightterm.Bright</string>
</dict></plist>
PLIST
  printf 'terminal with a window\n' >"$contents/MacOS/bright"
  printf 'worker\n' >"$contents/MacOS/lumen-decoder-worker"
  printf 'holder\n' >"$contents/MacOS/lumen-holder"
  chmod +x "$contents/MacOS/bright" "$contents/MacOS/lumen-decoder-worker" "$contents/MacOS/lumen-holder"
}

expect() {
  local desc="$1" want="$2" rc=0
  shift 2
  "$VERIFY" "$@" >/dev/null 2>&1 || rc=$?
  if [[ "$rc" -eq "$want" ]]; then
    echo "ok   $desc"
  else
    echo "FAIL $desc (exit $rc, wanted $want)"
    FAILED=1
  fi
}

set_up good
expect "a complete app passes" 0 "$WORK/good"

for monitor in ram disk tokens; do
  set_up "no-$monitor"
  rm "$WORK/no-$monitor/Bright.app/Contents/Helpers/$monitor"
  expect "missing $monitor is refused" 1 "$WORK/no-$monitor"
done
set_up badpin
printf 'invalid\n' >"$WORK/badpin/Bright.app/Contents/Resources/lunatui/revision"
expect "wrong Lunatui revision is refused" 1 "$WORK/badpin"

set_up noworker; rm "$WORK/noworker/Bright.app/Contents/MacOS/lumen-decoder-worker"
expect "an app without the decoder worker is refused" 1 "$WORK/noworker"

set_up noterm; rm "$WORK/noterm/Bright.app/Contents/MacOS/bright"
expect "an app without Bright is refused" 1 "$WORK/noterm"

set_up noholder; rm "$WORK/noholder/Bright.app/Contents/MacOS/lumen-holder"
expect "an app without the holder is refused" 1 "$WORK/noholder"

set_up noicon; rm "$WORK/noicon/Bright.app/Contents/Resources/Bright.icns"
expect "an app without its icon file is refused" 1 "$WORK/noicon"

set_up noiconkey
sed -i.bak 's/CFBundleIconFile/CFBundleIconFileX/' "$WORK/noiconkey/Bright.app/Contents/Info.plist"
rm "$WORK/noiconkey/Bright.app/Contents/Info.plist.bak"
expect "an app whose Info.plist names no icon is refused" 1 "$WORK/noiconkey"

set_up wrongicon; printf 'not an icon\n' >"$WORK/wrongicon/Bright.app/Contents/Resources/Bright.icns"
expect "an app whose icon file has other contents is refused" 1 "$WORK/wrongicon"

set_up wrongiconname
sed -i.bak 's#<key>CFBundleIconFile</key><string>Bright</string>#<key>CFBundleIconFile</key><string>Other</string>#' "$WORK/wrongiconname/Bright.app/Contents/Info.plist"
rm "$WORK/wrongiconname/Bright.app/Contents/Info.plist.bak"
mv "$WORK/wrongiconname/Bright.app/Contents/Resources/Bright.icns" "$WORK/wrongiconname/Bright.app/Contents/Resources/Other.icns"
expect "an app whose Info.plist names another icon is refused" 1 "$WORK/wrongiconname"

set_up nolist; rm "$WORK/nolist/Bright.app/Contents/Info.plist"
expect "an app without Info.plist is refused" 1 "$WORK/nolist"

set_up wrongid
sed -i.bak 's/app\.brightterm\.Bright/example.invalid.Bright/' "$WORK/wrongid/Bright.app/Contents/Info.plist"
rm "$WORK/wrongid/Bright.app/Contents/Info.plist.bak"
expect "a wrong bundle identifier is refused" 1 "$WORK/wrongid"

set_up nowindow
printf 'this build has no window: build with --features window\n' >>"$WORK/nowindow/Bright.app/Contents/MacOS/bright"
expect "a terminal built without the window feature is refused" 1 "$WORK/nowindow"

set_up notexec; chmod -x "$WORK/notexec/Bright.app/Contents/MacOS/lumen-decoder-worker"
expect "a worker that is not executable is refused" 1 "$WORK/notexec"

set_up hostile
cp "$WORK/hostile/Bright.app/Contents/MacOS/lumen-decoder-worker" "$WORK/hostile/Bright.app/Contents/MacOS/lumen-decoder-hostile"
expect "the test-only hostile worker is refused" 1 "$WORK/hostile"

set_up link
rm "$WORK/link/Bright.app/Contents/MacOS/lumen-decoder-worker"
ln -s "$WORK/good/Bright.app/Contents/MacOS/lumen-decoder-worker" "$WORK/link/Bright.app/Contents/MacOS/lumen-decoder-worker"
expect "a worker that is a link is refused" 1 "$WORK/link"

expect "a missing directory is refused" 1 "$WORK/nope"
expect "no argument is a usage error" 2
expect "an option is a usage error" 2 --bogus

exit "$FAILED"

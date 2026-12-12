#!/usr/bin/env bash
# Tests for release-notes-stable.sh and verify-attach-files.sh on stand-in files.
# The passing cases show the scripts are not refusing everything.
set -euo pipefail

DIR="$(cd "$(dirname "$0")" && pwd)"
NOTES="$DIR/release-notes-stable.sh"
ATTACH="$DIR/verify-attach-files.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
FAILED=0
V=0.1.0

expect() {
  local desc="$1" want="$2" rc=0
  shift 2
  "$@" >"$WORK/out" 2>&1 || rc=$?
  if [[ "$want" == ok && $rc -eq 0 ]] || [[ "$want" == fail && $rc -ne 0 ]]; then
    echo "ok   $desc"
  else
    echo "FAIL $desc (exit $rc)"
    sed 's/^/     /' "$WORK/out"
    FAILED=1
  fi
}

sums() {
  if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi
}

mkdir "$WORK/dist"
printf 'image\n' >"$WORK/dist/Bright-$V.dmg"
(cd "$WORK/dist" && sums Bright-$V.dmg | sed 's/  \*/  /' >SHA256SUMS)
expect "notes for a stable tag are written" ok "$NOTES" "v$V" "$WORK/dist" "$WORK/notes.md"
expect "the notes name the disk image and carry the checksums" ok bash -c \
  "grep -q 'Bright-$V.dmg' '$WORK/notes.md' && grep -q 'SHA256SUMS' '$WORK/notes.md'"
expect "a preview tag is refused" fail "$NOTES" "v$V-preview.1" "$WORK/dist" "$WORK/n1.md"
expect "a tag that is not a version is refused" fail "$NOTES" "latest" "$WORK/dist" "$WORK/n2.md"
expect "a flag in place of the tag is refused" fail "$NOTES" --help "$WORK/dist" "$WORK/n3.md"
mkdir "$WORK/nosums" && cp "$WORK/dist/Bright-$V.dmg" "$WORK/nosums/"
expect "no checksums is refused" fail "$NOTES" "v$V" "$WORK/nosums" "$WORK/n4.md"
mkdir "$WORK/other" && printf 'x  Bright-9.9.9.dmg\n' >"$WORK/other/SHA256SUMS"
expect "checksums that miss the image are refused" fail "$NOTES" "v$V" "$WORK/other" "$WORK/n5.md"

for set in good-win good-linux mixed; do mkdir "$WORK/$set"; done
printf x >"$WORK/good-win/Bright-$V-windows-x64.zip"
printf x >"$WORK/good-win/Bright-$V-windows-x64.msi"
printf x >"$WORK/good-linux/bright-$V-linux-x86_64.tar.gz"
printf x >"$WORK/good-linux/bright-$V-linux-arm64.tar.gz"
cp "$WORK/good-win"/* "$WORK/good-linux"/* "$WORK/mixed/"
expect "the Windows files can be attached alone" ok "$ATTACH" "$V" "$WORK/good-win"
expect "the Linux files can be attached alone" ok "$ATTACH" "$V" "$WORK/good-linux"
expect "all four can be attached together" ok "$ATTACH" "$V" "$WORK/mixed"
mkdir "$WORK/none"
expect "nothing to attach is refused" fail "$ATTACH" "$V" "$WORK/none"
mkdir "$WORK/stray" && cp "$WORK/good-win"/* "$WORK/stray/" && touch "$WORK/stray/notes.md"
expect "an unknown file is refused" fail "$ATTACH" "$V" "$WORK/stray"
mkdir "$WORK/dmg" && cp "$WORK/dist/Bright-$V.dmg" "$WORK/dmg/"
expect "a second disk image is refused" fail "$ATTACH" "$V" "$WORK/dmg"
mkdir "$WORK/empty" && : >"$WORK/empty/Bright-$V-windows-x64.zip"
expect "an empty file is refused" fail "$ATTACH" "$V" "$WORK/empty"
expect "files of another version are refused" fail "$ATTACH" 0.2.0 "$WORK/good-win"
expect "a flag in place of the version is refused" fail "$ATTACH" --help "$WORK/good-win"
expect "a preview version is refused" fail "$ATTACH" "$V-preview.1" "$WORK/good-win"
SUMS="$DIR/write-release-sums.sh"
for set in only-image image-and-windows everything; do mkdir "$WORK/s-$set"; done
cp "$WORK/dist/Bright-$V.dmg" "$WORK/s-only-image/"
cp "$WORK/dist/Bright-$V.dmg" "$WORK/s-image-and-windows/"
printf x >"$WORK/s-image-and-windows/Bright-$V-windows-x64.zip"
cp "$WORK/good-win"/* "$WORK/good-linux"/* "$WORK/dist/Bright-$V.dmg" "$WORK/s-everything/"
expect "checksums cover a release with only the disk image" ok "$SUMS" "$WORK/s-only-image"
expect "checksums cover the disk image and a Windows file, with no Linux file" ok "$SUMS" "$WORK/s-image-and-windows"
expect "that sums list both files" ok bash -c "[ \$(wc -l < '$WORK/s-image-and-windows/SHA256SUMS') -eq 2 ] && grep -q windows '$WORK/s-image-and-windows/SHA256SUMS'"
expect "checksums cover every platform" ok "$SUMS" "$WORK/s-everything"
expect "an existing SHA256SUMS is rewritten, not summed" ok bash -c "'$SUMS' '$WORK/s-everything' && [ \$(wc -l < '$WORK/s-everything/SHA256SUMS') -eq 5 ] && ! grep -q SHA256SUMS '$WORK/s-everything/SHA256SUMS'"
mkdir "$WORK/s-empty"
expect "an empty directory is refused" fail "$SUMS" "$WORK/s-empty"
exit "$FAILED"

#!/usr/bin/env bash
# Write the notes for a stable release of Bright.
#
# usage: release-notes-stable.sh TAG DIST_DIR OUTPUT_FILE
#
# TAG is like v0.1.0. DIST_DIR holds the disk image and its SHA256SUMS. The text
# is fixed apart from the tag and the checksums, so a tag message or an
# artifact name cannot add private text to it; the caller still runs
# scripts/check-public-text.sh over the result.
set -euo pipefail

if [[ $# -ne 3 || "$1" == -* ]]; then
  echo "usage: release-notes-stable.sh TAG DIST_DIR OUTPUT_FILE" >&2
  exit 2
fi
tag="$1"
dist="$2"
out="$3"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
  echo "release-notes-stable: not a stable tag: $tag" >&2
  exit 1
}
version="${tag#v}"
[[ -f "$dist/SHA256SUMS" ]] || { echo "release-notes-stable: no SHA256SUMS in $dist" >&2; exit 1; }
grep -Eq "^[0-9a-f]{64}  Bright-${version//./\\.}\\.dmg\$" "$dist/SHA256SUMS" || {
  echo "release-notes-stable: SHA256SUMS does not list Bright-${version}.dmg" >&2
  exit 1
}

{
  printf '# Bright %s\n\n' "$version"
  printf 'Bright, the Lumen terminal, for macOS on Apple Silicon.\n\n'
  printf 'The disk image is signed with a Developer ID, notarized by Apple and stapled, so Gatekeeper opens it without a warning. Open it and drag Bright to Applications.\n\n'
  printf 'Linux and Windows packages are added to this release when they are ready.\n\n'
  printf '## Checksums\n\nSHA256SUMS lists every file in this release. Check a download with `shasum -a 256 -c SHA256SUMS --ignore-missing`.\n\n```\n'
  cat "$dist/SHA256SUMS"
  printf '```\n'
} >"$out"
echo "release-notes-stable: wrote $out"

#!/usr/bin/env bash
# Check the files to attach to an existing stable release.
#
# usage: verify-attach-files.sh VERSION DIR
#
# DIR may hold only Windows and Linux release files named for VERSION, and at
# least one of them: Bright-<version>-windows-x64.zip and .msi,
# bright-<version>-linux-x86_64.tar.gz and bright-<version>-linux-arm64.tar.gz.
# Each must be a non-empty file. Anything else is refused, so a stray artifact
# cannot reach the release.
set -euo pipefail

if [[ $# -ne 2 || "$1" == -* ]]; then
  echo "usage: verify-attach-files.sh VERSION DIR" >&2
  exit 2
fi
version="$1"
dir="$2"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "verify-attach-files: not a version: $version" >&2; exit 1; }
[[ -d "$dir" ]] || { echo "verify-attach-files: no directory $dir" >&2; exit 1; }
allowed=(
  "Bright-${version}-windows-x64.zip"
  "Bright-${version}-windows-x64.msi"
  "bright-${version}-linux-x86_64.tar.gz"
  "bright-${version}-linux-arm64.tar.gz"
)
bad=0
count=0
while IFS= read -r found; do
  name="${found##*/}"
  known=0
  for f in "${allowed[@]}"; do
    [[ "$name" == "$f" ]] && known=1
  done
  if [[ $known -eq 0 || ! -f "$found" || ! -s "$found" ]]; then
    echo "verify-attach-files: refused $name" >&2
    bad=1
  else
    count=$((count + 1))
  fi
done < <(find "$dir" -mindepth 1 -print | LC_ALL=C sort)
if [[ $count -eq 0 ]]; then
  echo "verify-attach-files: nothing to attach" >&2
  bad=1
fi
exit "$bad"

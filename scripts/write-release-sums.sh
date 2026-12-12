#!/usr/bin/env bash
# Write SHA256SUMS for every file in a release directory.
#
# usage: write-release-sums.sh DIR
#
# Lists the files itself, so a directory that holds only some of the platforms'
# files works (a shell pattern for a platform with no file would stay a literal
# name and fail). SHA256SUMS is rewritten, never summed.
set -euo pipefail

if [[ $# -ne 1 || "$1" == -* ]]; then
  echo "usage: write-release-sums.sh DIR" >&2
  exit 2
fi
dir="$1"
[[ -d "$dir" ]] || { echo "write-release-sums: no directory $dir" >&2; exit 1; }
cd "$dir"
files=()
while IFS= read -r f; do files+=("$f"); done < <(find . -mindepth 1 -maxdepth 1 -type f ! -name SHA256SUMS -exec basename {} \; | LC_ALL=C sort)
[[ ${#files[@]} -gt 0 ]] || { echo "write-release-sums: no files in $dir" >&2; exit 1; }
if command -v sha256sum >/dev/null; then
  sha256sum -- "${files[@]}" > SHA256SUMS
else
  shasum -a 256 -- "${files[@]}" | sed 's/  \*/  /' > SHA256SUMS
fi

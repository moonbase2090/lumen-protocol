#!/usr/bin/env bash
# Turn a Linux package directory into a release tarball and its checksum.
#
# usage: archive-bright-linux.sh PACKAGE_DIR OUTPUT_DIR VERSION ARCH
#
# Writes OUTPUT_DIR/bright-VERSION-linux-ARCH.tar.gz and a .sha256 file beside
# it. The tarball keeps the package directory as its top level and the
# permissions of every file, with root as the owner.
set -euo pipefail

if [[ $# != 4 || "$1" == -* || "$2" == -* ]]; then
  echo "usage: archive-bright-linux.sh PACKAGE_DIR OUTPUT_DIR VERSION ARCH" >&2
  exit 2
fi
package="${1%/}"
output_dir="$2"
version="$3"
arch="$4"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.]+)?$ ]] || {
  echo "archive-bright-linux: VERSION must look like 0.1.0 or 0.1.0-preview.6" >&2
  exit 2
}
[[ "$arch" =~ ^[A-Za-z0-9_]+$ ]] || {
  echo "archive-bright-linux: ARCH may contain only letters, digits and underscore" >&2
  exit 2
}
[[ -d "$package" && ! -L "$package" && -x "$package/bin/bright" ]] || {
  echo "archive-bright-linux: not a Bright package directory: $package" >&2
  exit 1
}

name="bright-$version-linux-$arch.tar.gz"
mkdir -p "$output_dir"
if tar --version 2>&1 | grep -q 'GNU tar'; then
  owner=(--owner=0 --group=0 --numeric-owner --sort=name)
else
  owner=(--uid 0 --gid 0 --numeric-owner)
fi
tar -C "$(dirname "$package")" "${owner[@]}" -czf "$output_dir/$name" "$(basename "$package")"
# macOS has shasum and not sha256sum. The .sha256 file stays in sha256sum's layout.
if command -v sha256sum >/dev/null; then
  (cd "$output_dir" && sha256sum "$name" >"$name.sha256")
else
  (cd "$output_dir" && shasum -a 256 "$name" >"$name.sha256")
fi
echo "$output_dir/$name"

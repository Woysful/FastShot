#!/usr/bin/env bash
# Builds an Arch package into dist/.
#   ./build.sh       build only
#   ./build.sh -i    build and install with pacman
# Other arguments are passed to makepkg as well.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"

if ! command -v makepkg >/dev/null; then
    echo "makepkg is required: build on an Arch-based system (or in an Arch distrobox container)." >&2
    exit 1
fi

# A copy left by the old install.sh would take priority over the package.
old_bin="$HOME/.local/bin/fastshot"
old_desktop="${XDG_DATA_HOME:-$HOME/.local/share}/applications/io.github.woysful.fastshot.desktop"
if [[ -e "$old_bin" || -e "$old_desktop" ]]; then
    echo "Warning: remove the old installation, otherwise it takes priority over the package:" >&2
    echo "  rm -f '$old_bin' '$old_desktop'" >&2
fi

# A stable timestamp keeps cargo from recompiling C code on every run.
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
export SOURCE_DATE_EPOCH

cd packaging
PKGDEST="$(dirname "$PWD")/dist" makepkg --force --syncdeps "$@"
echo "The package is in dist/"

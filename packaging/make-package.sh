#!/usr/bin/env bash
# Wraps an already built binary into a .deb or .rpm package in dist/.
#   make-package.sh deb|rpm path/to/fastshot
set -euo pipefail

format="${1:?usage: make-package.sh deb|rpm BINARY}"
binary="$(readlink -f "${2:?usage: make-package.sh deb|rpm BINARY}")"
cd "$(dirname "$(readlink -f "$0")")/.."

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
root="$work/root"
chmod 755 "$work"
mkdir -p dist

install -Dm755 "$binary" "$root/usr/bin/fastshot"
# KWin grants screen capture only if Exec matches the real binary path.
install -d "$root/usr/share/applications" "$root/usr/share/kglobalaccel"
sed 's|@BIN@|/usr/bin/fastshot|g' assets/fastshot.desktop \
    > "$root/usr/share/applications/io.github.woysful.fastshot.desktop"
# Lists FastShot and its actions on the KDE Shortcuts page.
cp "$root/usr/share/applications/io.github.woysful.fastshot.desktop" "$root/usr/share/kglobalaccel/"

case "$format" in
    deb)
        install -Dm644 LICENSE "$root/usr/share/doc/fastshot/copyright"
        arch="$(dpkg --print-architecture)"
        glibc="$(getconf GNU_LIBC_VERSION | awk '{print $2}')"
        install -d "$root/DEBIAN"
        # Several libraries are loaded at run time, so they are listed by hand.
        cat > "$root/DEBIAN/control" <<CONTROL
Package: fastshot
Version: $version
Section: graphics
Priority: optional
Architecture: $arch
Maintainer: Woysful <Woysful@users.noreply.github.com>
Homepage: https://github.com/Woysful/FastShot
Depends: libc6 (>= $glibc), libgcc-s1, kwin-wayland, libwayland-client0, libwayland-cursor0, libwayland-egl1, libxkbcommon0, libegl1, libgl1, fontconfig
Description: Fast screenshot and annotation tool for KDE Plasma
 Captures through KWin and lets you annotate before copying or saving.
CONTROL
        dpkg-deb --root-owner-group --build "$root" "dist/fastshot_${version}_${arch}.deb"
        ;;
    rpm)
        install -Dm644 LICENSE "$root/usr/share/licenses/fastshot/LICENSE"
        cat > "$work/fastshot.spec" <<SPEC
%define debug_package %{nil}
%define _build_id_links none
Name:     fastshot
Version:  $version
Release:  1
Summary:  Fast screenshot and annotation tool for KDE Plasma
License:  GPL-3.0-only
URL:      https://github.com/Woysful/FastShot
# Several libraries are loaded at run time, so they are listed by hand.
Requires: kwin, libwayland-client, libwayland-cursor, libwayland-egl, libxkbcommon, libglvnd-egl, libglvnd-glx, fontconfig

%description
Captures through KWin and lets you annotate before copying or saving.

%install
cp -a $root/. %{buildroot}/

%files
/usr/bin/fastshot
/usr/share/applications/io.github.woysful.fastshot.desktop
/usr/share/kglobalaccel/io.github.woysful.fastshot.desktop
%license /usr/share/licenses/fastshot/LICENSE
SPEC
        rpmbuild -bb --quiet --define "_topdir $work/rpm" --define "_rpmdir $PWD/dist" \
            --define "_rpmfilename %{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}.rpm" "$work/fastshot.spec"
        ;;
    *)
        echo "unknown format: $format" >&2
        exit 1
        ;;
esac

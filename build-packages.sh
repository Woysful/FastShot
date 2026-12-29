#!/usr/bin/env bash
# Builds .deb and .rpm packages into dist/ inside throwaway containers.
#   ./build-packages.sh           both
#   ./build-packages.sh deb       Debian package only
#   ./build-packages.sh rpm       Fedora package only
# The base images can be overridden, for example DEB_IMAGE=docker.io/library/ubuntu:24.04
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"

DEB_IMAGE="${DEB_IMAGE:-docker.io/library/debian:trixie}"
RPM_IMAGE="${RPM_IMAGE:-registry.fedoraproject.org/fedora:latest}"

if ! command -v podman >/dev/null; then
    echo "podman is required: sudo pacman -S podman" >&2
    exit 1
fi

build() {
    local format="$1" image="$2"
    echo "==> Building the .$format package in $image"
    # The named volume keeps Rust and the downloaded crates between runs.
    podman run --rm --security-opt label=disable \
        -v "$PWD:/src" -v "fastshot-cargo-$format:/cache" -w /src \
        "$image" bash packaging/container-build.sh "$format"
}

case "${1:-all}" in
    deb) build deb "$DEB_IMAGE" ;;
    rpm) build rpm "$RPM_IMAGE" ;;
    all)
        build deb "$DEB_IMAGE"
        build rpm "$RPM_IMAGE"
        ;;
    *)
        echo "usage: $0 [deb|rpm|all]" >&2
        exit 1
        ;;
esac

ls -1 dist/

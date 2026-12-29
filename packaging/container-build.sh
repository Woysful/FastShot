#!/usr/bin/env bash
# Runs inside the container started by ../build-packages.sh.
set -euo pipefail

format="${1:?usage: container-build.sh deb|rpm}"
cd "$(dirname "$(readlink -f "$0")")/.."

if [[ "$format" == deb ]]; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y -qq build-essential ca-certificates curl pkg-config >/dev/null
else
    dnf install -y -q gcc gcc-c++ make curl pkgconf-pkg-config rpm-build >/dev/null
fi

# Distribution compilers can be too old for the dependencies, so use rustup.
export RUSTUP_HOME=/cache/rustup CARGO_HOME=/cache/cargo
export PATH="$CARGO_HOME/bin:$PATH"
if ! command -v cargo >/dev/null; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi

# A target directory of its own: binaries depend on the distribution's glibc.
target="target/container-$format"
cargo build --release --locked --target-dir "$target"
bash packaging/make-package.sh "$format" "$target/release/fastshot"

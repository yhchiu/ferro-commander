#!/bin/sh
# Builds the Debian package in `dist`, in a Debian 10 container. Needs Docker,
# and Rust installed with rustup, which the container uses too.
set -eu
cd "$(dirname "$0")/.."

cargo_home=${CARGO_HOME:-$HOME/.cargo}
rustup_home=${RUSTUP_HOME:-$HOME/.rustup}
toolchain=$rustup_home/toolchains/$(rustup show active-toolchain | cut -d ' ' -f 1)
# The container needs no network this way.
cargo fetch --locked

docker build --quiet --network host --tag ferro-debian-10 packaging/debian
docker run --rm --network none --user "$(id -u):$(id -g)" \
    --volume "$PWD:$PWD" --workdir "$PWD" \
    --volume "$cargo_home:$cargo_home" --env "CARGO_HOME=$cargo_home" \
    --volume "$toolchain:$toolchain:ro" --env "PATH=$toolchain/bin:/usr/bin:/bin" \
    --env CARGO_NET_OFFLINE=true \
    ferro-debian-10 packaging/debian/build.sh

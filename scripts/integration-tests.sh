#!/bin/sh
# Runs the tests that need real FTP, Samba, SSH, NFS and WebDAV servers, which it
# starts in a container. Needs Docker. Arguments are passed on to `cargo test`.
set -eu
cd "$(dirname "$0")/.."

name=ferro-test-servers
docker build --quiet --network host --tag "$name" scripts/test-servers
keys=$(mktemp -d)
container=$(docker run --detach --rm --network host --env OWNER="$(id -u)" \
    --volume "$keys:/keys" --tmpfs /srv/small:size=4m \
    --tmpfs /srv/nfs --tmpfs /srv/nfs/small:size=4m --cap-add DAC_READ_SEARCH \
    --tmpfs /srv/webdav/small:size=4m "$name")
trap 'docker stop --time 1 "$container" >/dev/null; rm -rf "$keys"' EXIT

for _ in $(seq 20); do
    docker logs "$container" 2>&1 | grep -q '^ready$' && break
    sleep 1
done
sleep 1

export FERRO_TEST_SERVER=127.0.0.1 FERRO_TEST_KEYS="$keys"
cargo test --package 'ferro-plugin-*' "$@" -- --ignored
cargo test --package ferro-commander --test servers --test resuming "$@" -- --ignored

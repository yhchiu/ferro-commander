#!/bin/sh
# Runs the tests that need real FTP and Samba servers, which it starts in a
# container. Needs Docker. Arguments are passed on to `cargo test`.
set -eu
cd "$(dirname "$0")/.."

name=ferro-test-servers
docker build --quiet --network host --tag "$name" scripts/test-servers
container=$(docker run --detach --rm --network host "$name")
trap 'docker stop --time 1 "$container" >/dev/null' EXIT

for _ in 1 2 3 4 5 6 7 8 9 10; do
    docker logs "$container" 2>&1 | grep -q '^ready$' && break
    sleep 1
done
sleep 1

FERRO_TEST_SERVER=127.0.0.1 cargo test --package 'ferro-plugin-*' "$@" -- --ignored
FERRO_TEST_SERVER=127.0.0.1 cargo test --package ferro-commander --test servers --test resuming "$@" -- --ignored

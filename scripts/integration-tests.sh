#!/bin/sh
# Runs the tests that need real FTP, Samba, SSH, NFS, WebDAV and S3 servers, which it
# starts in a container, and again in one that only proxy servers lead into. The tests
# for cloud drives play the services themselves, for the rclone of the container. Needs
# Docker, and tar, zip, 7z, unrar, bsdtar, genisoimage, zstd and lzip for the archives.
# Arguments are passed on to `cargo test`.
set -eu
cd "$(dirname "$0")/.."

name=ferro-test-servers
docker build --quiet --network host --tag "$name" scripts/test-servers
keys=$(mktemp -d)
run() {
    docker run --detach --rm --tmpfs /srv/small:size=4m \
        --tmpfs /srv/nfs --tmpfs /srv/nfs/small:size=4m --cap-add DAC_READ_SEARCH \
        --tmpfs /srv/webdav/small:size=4m --tmpfs /srv/s3/small:size=4m "$@"
}
hidden=
container=$(run --network host --env OWNER="$(id -u)" --volume "$keys:/keys" "$name")
trap 'docker stop --time 1 "$container" $hidden >/dev/null; rm -rf "$keys"' EXIT
hidden=$(run --add-host hidden.example:127.0.0.1 --add-host files.hidden.example:127.0.0.1 \
    --publish 127.0.0.1:3128:3128 --publish 127.0.0.1:1080:1080 "$name" /servers/hidden.sh)

for one in "$container" "$hidden"; do
    for _ in $(seq 20); do
        docker logs "$one" 2>&1 | grep -q '^ready$' && break
        sleep 1
    done
done
sleep 1

docker cp --quiet "$container:/usr/local/bin/rclone" "$keys/rclone"
export FERRO_TEST_SERVER=127.0.0.1 FERRO_TEST_KEYS="$keys" FERRO_RCLONE="$keys/rclone"
cargo test --package 'ferro-plugin-*' "$@" -- --ignored
cargo test --package ferro-commander --test archives --test cloud --test copying \
    --test large_files --test servers --test resuming "$@" -- --ignored

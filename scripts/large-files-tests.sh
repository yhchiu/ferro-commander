#!/bin/sh
# Measures what the program needs for files of 5 GiB: memory, room for temporary files,
# network and time, on this computer and with real servers in a container. Prints tables, and
# fails if something needs more than the limits in the tests, which are the same for the
# small files that `cargo test` uses. Needs Docker, and takes about half an hour.
#
#   scripts/large-files-tests.sh [PART]    Only tasks whose names contain this, such as "zip:"
#
# SIZE=1024    Files with so many MiB
# FOLDER=...   Where the files are. They need room for four of them, and Docker for two where
#              it keeps its volumes, which can be the same. Everything is removed at the end
set -eu
cd "$(dirname "$0")/.."

only=${1:-}
size=${SIZE:-5120}
folder=${FOLDER:-${TMPDIR:-/tmp}}

# Ends this script if there is not enough room for so many files. The program itself leaves up
# to 2 GB free.
check_room() {
    free=$(echo "$2" | awk 'NR == 2 { print $4 }')
    needed=$((size * $3 + 2048))
    if [ "$free" -lt "$needed" ]; then
        echo "$1 has $free MiB left, but $needed MiB are needed. Use SIZE or FOLDER." >&2
        exit 1
    fi
}
check_room "$folder" "$(df -Pm "$folder")" 4

name=ferro-test-servers
. scripts/test-servers/containers.sh
build_image >/dev/null
files=$(mktemp -d "$folder/ferro-large.XXXXXX")
container=
trap 'docker stop --time 1 $container >/dev/null 2>&1; rm -rf "$files"' EXIT
trap 'exit 1' HUP INT TERM
mkdir "$files/keys"
# Volumes, as the folders would be in memory or in the slow layers of the container otherwise.
container=$(run --network host --env OWNER="$(id -u)" --volume "$files/keys:/keys" \
    --volume /srv/files --volume /srv/nfs/open --volume /srv/webdav/files \
    --volume /srv/s3/files --volume /home/tester/large-files "$name")
wait_for "$container"
check_room "The folder for volumes of Docker" "$(docker exec "$container" df -Pm /srv/files)" 2
docker exec "$container" chown tester /home/tester/large-files
docker cp --quiet "$container:/usr/local/bin/rclone" "$files/rclone"

# Optimising across crates takes long and changes little here.
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export TMPDIR="$files" FERRO_TEST_SIZE="$size" FERRO_TEST_ONLY="$only"
export FERRO_RCLONE="$files/rclone"
cargo build --quiet --release --package 'ferro-plugin-*'
result=0
cargo test --quiet --release --package ferro-commander --test large_files -- \
    --include-ignored --nocapture --test-threads 1 || result=1
case "rclone: copying there and back" in
    *"$only"*)
        cargo test --quiet --release --package ferro-plugin-rclone large_files_need_little -- \
            --ignored --nocapture || result=1
        ;;
esac
exit "$result"

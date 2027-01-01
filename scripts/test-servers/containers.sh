# Starts containers with the servers of this folder. For scripts that set `name`, the image.

build_image() {
    docker build --quiet --network host --tag "$name" scripts/test-servers
}

# Prints the container. Arguments are passed on to `docker run`.
run() {
    docker run --detach --rm --tmpfs /srv/small:size=4m \
        --tmpfs /srv/nfs --tmpfs /srv/nfs/small:size=4m --cap-add DAC_READ_SEARCH \
        --tmpfs /srv/webdav/small:size=4m --tmpfs /srv/s3/small:size=4m "$@"
}

# Waits until the servers of all these containers work.
wait_for() {
    for one in "$@"; do
        for _ in $(seq 20); do
            docker logs "$one" 2>&1 | grep -q '^ready$' && break
            sleep 1
        done
    done
    sleep 1
}

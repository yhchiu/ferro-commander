#!/bin/sh
# Runs the tests for drives in a virtual machine, where nothing can happen to the drives of
# this computer, and where the kernel has what it takes for encrypted ones. Needs Docker and
# QEMU.
#   scripts/volume-tests-vm.sh [IMAGE [PROGRAM]]
# IMAGE is a Docker image such as debian:13. PROGRAM is needed if the tests that are built
# here do not run there because the image is too old.
set -eu
cd "$(dirname "$0")/.."

image=${1:-debian:13}
program=${2:-}
if [ -z "$program" ]; then
    program=$(cargo test --package ferro-volumes --test udisks --no-run --message-format json \
        | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -1)
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

docker build --quiet --network host --build-arg "IMAGE=$image" --tag ferro-volume-tests \
    scripts/volume-tests-vm >/dev/null
# All files of the container become the first file system of the virtual machine.
docker run --rm --network none --volume "$program:/program:ro" ferro-volume-tests sh -c '
    cp /program /tests
    find . -xdev -path ./boot -prune -o -print | cpio --quiet --create --format newc | gzip -1
' >"$work/files"
docker run --rm --network none ferro-volume-tests sh -c 'cat /boot/vmlinuz-*' >"$work/kernel"

speed="-accel tcg"
[ -w /dev/kvm ] && speed="-accel kvm -cpu host"
# shellcheck disable=SC2086
timeout 600 qemu-system-x86_64 $speed -m 4G -smp 2 -nographic -no-reboot \
    -kernel "$work/kernel" -initrd "$work/files" \
    -append "console=ttyS0 quiet panic=-1 rdinit=/init" | tee "$work/log"
grep -q "all is well" "$work/log"

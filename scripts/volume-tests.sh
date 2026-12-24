#!/bin/sh
# Runs the tests that mount and unmount real drives, for which disk images stand
# in. Needs root, dbus-daemon, udisks2, udev, e2fsprogs and cryptsetup. Uses a D-Bus
# of its own, so it also works in containers and leaves the desktop alone.
set -eu
cd "$(dirname "$0")/.."

[ "$(id -u)" = 0 ] || { echo "$0: needs root to attach disk images" >&2; exit 1; }

# Build first, so that the services are only up while they are needed.
cargo test --quiet --package ferro-volumes --no-run

work=$(mktemp -d)
pids=
trap 'kill $pids 2>/dev/null || true; rm -rf "$work"' EXIT

cat >"$work/bus.conf" <<END
<busconfig>
  <type>system</type>
  <listen>unix:path=$work/bus</listen>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
  </policy>
</busconfig>
END
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$work/bus"
dbus-daemon --config-file="$work/bus.conf" --nofork &
pids="$pids $!"
if ! pidof systemd-udevd >/dev/null; then
    /lib/systemd/systemd-udevd >/dev/null 2>&1 &
    pids="$pids $!"
fi
while [ ! -S "$work/bus" ]; do sleep 0.1; done
/usr/libexec/udisks2/udisksd --no-debug >/dev/null 2>&1 &
pids="$pids $!"
sleep 1

skip=
modprobe -q dm-crypt 2>/dev/null || true
if ! grep -q device-mapper /proc/misc; then
    echo "This kernel has no device mapper, so there is no test with a locked drive." \
        "scripts/volume-tests-vm.sh has one."
    skip="--skip a_password_opens"
fi
# shellcheck disable=SC2086
cargo test --quiet --package ferro-volumes "$@" -- --include-ignored $skip

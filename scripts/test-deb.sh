#!/bin/sh
# Installs the Debian package in a clean system, loads its plugins, starts the program
# there without a graphics card, and copies files with it, also out of an archive. Also
# starts the program from a disk that is only for reading. Needs Docker and dpkg-deb.
#
# Usage: test-deb.sh PACKAGE.deb [IMAGE] [FOLDER FOR PICTURES]
#
# IMAGE is a Docker image of Debian or Ubuntu, usually debian:10.
set -eu
package=$(realpath "$1")
image=${2:-debian:10}
pictures=$(realpath "${3:-$(mktemp -d)}")

disk=$(mktemp -d)
trap 'rm -rf "$disk"' EXIT
dpkg-deb --extract "$package" "$disk"
touch "$disk/usr/bin/portable.txt"
mkdir "$disk/usr/bin/settings"
echo '{"theme": "light"}' > "$disk/usr/bin/settings/settings.json"

docker run --rm --interactive --network host \
    --volume "$package:/package.deb:ro" --volume "$pictures:/pictures" \
    --volume "$disk:/disk:ro" \
    "$image" sh -eu <<'INSIDE'
. /etc/os-release
echo "$PRETTY_NAME"
# Shows what was on the screen if something does not work. A program that does not end gets
# stopped, because nobody would see that.
trap '[ $? = 0 ] || import -window root "/pictures/$ID-$VERSION_ID-failed.png" || true' EXIT
start() {
    timeout 150 ferrocmd "$@" 2> /tmp/log &
    program=$!
}
if [ "$ID $VERSION_ID" = 'debian 10' ]; then
    printf 'deb http://archive.debian.org/%s main\n' \
        'debian buster' 'debian-security buster/updates' > /etc/apt/sources.list
fi
export DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8
{
    apt-get -o Acquire::Check-Valid-Until=false update
    # Recommended packages are left out, so this shows that the program can do
    # without them. The second line is for looking at it.
    apt-get install -y --no-install-recommends /package.deb
    apt-get install -y --no-install-recommends xvfb xdotool imagemagick desktop-file-utils \
        openbox
} > /tmp/apt.log 2>&1 || { tail -n 20 /tmp/apt.log; exit 1; }

desktop-file-validate /usr/share/applications/ferro-commander.desktop
ferrocmd --version
ferrocmd --plugins | tee /tmp/plugins
version=$(ferrocmd --version | grep -o '[0-9.]*$')
for plugin in archive ftp nfs rclone s3 sftp smb webdav; do
    grep -q "^$plugin: $version " /tmp/plugins || { echo "$plugin does not work"; exit 1; }
done
mkdir -p /tmp/left /tmp/right
echo content > /tmp/left/file.txt
# It looks for a free number, since the network is that of the host.
Xvfb -displayfd 3 -screen 0 1280x800x24 3> /tmp/display > /tmp/screen.log 2>&1 &
for _ in $(seq 100); do
    [ -s /tmp/display ] && break
    sleep 0.1
done
[ -s /tmp/display ] || { cat /tmp/screen.log; echo 'there is no screen'; exit 1; }
DISPLAY=:$(cat /tmp/display)
export DISPLAY FERRO_LOG=info
start /tmp/left /tmp/right
find_window() {
    for _ in $(seq 40); do
        window=$(xdotool search --onlyvisible --name 'Ferro Commander' || true)
        [ -n "$window" ] && break
        sleep 0.25
    done
    [ -n "$window" ] || { cat /tmp/log; echo 'there is no window'; exit 1; }
    sleep 1
    xdotool windowfocus "$window"
}
press() {
    for key in "$@"; do
        xdotool key "$key"
        sleep 0.4
    done
}
# Ends the program. It asks first as long as it still writes, which takes a while on a slow
# drive, so it is told to go on and asked again.
quit() {
    for _ in $(seq 25); do
        press "$1"
        sleep 1
        # One that has ended may still be there until somebody asks for its result.
        if ! grep -q '^State:.[^Z]' "/proc/$program/status" 2> /dev/null; then
            wait $program
            return
        fi
        press Escape
    done
    echo 'it does not end'
    exit 1
}
find_window
press ctrl+comma
import -window root "/pictures/$ID-$VERSION_ID-settings.png"
press Escape ctrl+a F5 Return
sleep 1
import -window root "/pictures/$ID-$VERSION_ID.png"
press ctrl+h
quit ctrl+q
cat /tmp/log
[ "$(cat /tmp/right/file.txt)" = content ]
grep -q '"show_hidden": true' "$HOME/.config/ferro-commander/settings.json"

tar -czf /tmp/sample.tar.gz -C /tmp/left file.txt
mkdir /tmp/unpacked
start /tmp/sample.tar.gz /tmp/unpacked
find_window
press ctrl+a F5 Return
sleep 1
import -window root "/pictures/$ID-$VERSION_ID-archive.png"
quit ctrl+q
[ "$(cat /tmp/unpacked/file.txt)" = content ]

# Whoever closes the window with a changed text is asked, also without OpenGL. The program
# that manages windows knows the key.
openbox > /dev/null 2>&1 &
manager=$!
# While it starts, it can miss that a window wants to be shown.
for _ in $(seq 40); do
    xdotool get_desktop > /dev/null 2>&1 && break
    sleep 0.25
done
mkdir /tmp/texts
echo ' text' > /tmp/texts/file.txt
start --renderer software /tmp/texts /tmp/right
find_window
press Down F4 n e w alt+F4
sleep 1
import -window root "/pictures/$ID-$VERSION_ID-closing.png"
kill -0 $program
press Escape ctrl+s
quit alt+F4
[ "$(cat /tmp/texts/file.txt)" = 'new text' ]
kill $manager

rm -r "$HOME/.config/ferro-commander"
mkdir /tmp/portable
PATH=/disk/usr/bin:$PATH
start /tmp/left /tmp/portable
find_window
press ctrl+h ctrl+a F5 Return
sleep 1
import -window root "/pictures/$ID-$VERSION_ID-portable.png"
quit ctrl+q
cat /tmp/log
[ "$(cat /tmp/portable/file.txt)" = content ]
[ ! -e "$HOME/.config/ferro-commander" ]
echo 'The package works.'
INSIDE

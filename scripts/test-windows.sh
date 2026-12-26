#!/bin/sh
# Starts the program of the Windows package in Wine that claims to be Windows 7,
# loads its plugins, copies a file with it, and drags one from one window to
# another. Needs Wine (with 32-bit support for i686), Xvfb, xdotool, ImageMagick
# and unzip.
#
# Usage: test-windows.sh PACKAGE.zip [FOLDER FOR PICTURES]
set -eu
package=$(realpath "$1")
name=$(basename "$package" .zip)
samples=$(realpath "$(dirname "$0")/../plugins/archive/tests/rar")
work=$(mktemp -d)
pictures=$(realpath "${2:-$work}")

# A Wine and a screen of its own, which are gone afterwards. It writes names in the
# encoding of the system, which has to know all characters.
export LC_ALL=C.UTF-8
export WINEPREFIX="$work/wine" WINEDEBUG=-all WINEDLLOVERRIDES='mscoree=;mshtml='
Xvfb -displayfd 3 -screen 0 1280x800x24 3> "$work/display" 2> /dev/null &
screen=$!
# Also shows what was on the screen if something does not work.
trap '[ $? = 0 ] || import -window root "$pictures/$name-failed.png" || true
    wineserver -k || true; kill $screen; rm -rf "$work"' EXIT
for _ in $(seq 100); do
    [ -s "$work/display" ] && break
    sleep 0.1
done
[ -s "$work/display" ] || { echo 'there is no screen'; exit 1; }
DISPLAY=:$(cat "$work/display")
export DISPLAY
wineboot --init > /dev/null 2>&1
wine winecfg -v win7 > /dev/null 2>&1
wine cmd /c ver 2> /dev/null | grep 'Windows 6.1'

unzip -q "$package" -d "$work"
drive=$WINEPREFIX/drive_c
wine "$work/$name/ferrocmd.exe" --plugins --config 'C:\config' | tr -d '\r' | tee "$work/plugins"
version=${name#ferro-commander-}
for plugin in archive ftp nfs rclone s3 sftp smb webdav; do
    grep -q "^$plugin: ${version%%-*} " "$work/plugins" || {
        echo "$plugin does not work"
        exit 1
    }
done
# From here on, programs that do not end are stopped, because nobody would see that.
mkdir "$drive/left" "$drive/right"
echo content > "$drive/left/file.txt"
cp "$samples/rar5-solid.rar" "$drive/sample.rar"
timeout 150 wine "$work/$name/ferrocmd.exe" --config 'C:\config' 'C:\left' 'C:\right' &
program=$!
find_window() {
    for _ in $(seq 80); do
        window=$(xdotool search --onlyvisible --name 'Ferro Commander' || true)
        [ -n "$window" ] && break
        sleep 0.25
    done
    [ -n "$window" ] || { echo 'there is no window'; exit 1; }
    sleep 1
    xdotool windowfocus "$window"
}
press() {
    for key in "$@"; do
        xdotool key "$key"
        sleep 0.5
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
import -window root "$pictures/$name-settings.png"
press Escape ctrl+a F5 Return
sleep 1
import -window root "$pictures/$name.png"
press ctrl+h
quit ctrl+q
[ "$(cat "$drive/right/file.txt")" = content ]
grep -q '"show_hidden": true' "$drive/config/settings.json"

# 7-Zip opens the archive.
mkdir "$drive/unpacked"
timeout 150 wine "$work/$name/ferrocmd.exe" --config 'C:\config' 'C:\sample.rar' 'C:\unpacked' &
program=$!
find_window
press ctrl+a F5 Return
sleep 2
import -window root "$pictures/$name-archive.png"
quit ctrl+q
[ "$(cat "$drive/unpacked/a.txt")" = first ]
[ "$(ls "$drive/unpacked" | wc -l)" = 6 ]

# Whoever closes the window with a changed text is asked, also without OpenGL.
mkdir "$drive/texts"
echo ' text' > "$drive/texts/file.txt"
timeout 150 wine "$work/$name/ferrocmd.exe" --renderer software --config 'C:\config' 'C:\texts' 'C:\right' &
program=$!
find_window
press Down F4 n e w alt+F4
sleep 1
import -window root "$pictures/$name-closing.png"
kill -0 $program
press Escape ctrl+s
quit alt+F4
[ "$(cat "$drive/texts/file.txt")" = 'new text' ]

# With its settings next to it.
touch "$work/$name/portable.txt"
timeout 150 wine "$work/$name/ferrocmd.exe" 'C:\left' 'C:\right' &
program=$!
find_window
press ctrl+h
quit ctrl+q
grep -q '"show_hidden": true' "$work/$name/settings/settings.json"
[ -z "$(find "$drive/users" -name 'Ferro Commander')" ]
rm -r "$work/$name/portable.txt" "$work/$name/settings"

# Two small windows side by side. Only the first one has a file.
mkdir "$drive/from" "$drive/to" "$drive/empty"
echo dragged > "$drive/from/dragged.txt"
programs=
windows=
for name_of_folder in from to; do
    config=$drive/config-$name_of_folder
    mkdir "$config"
    echo '{"sidebar": false, "window": {"size": [620, 500]}}' > "$config/settings.json"
    wine "$work/$name/ferrocmd.exe" --renderer software --config "C:\\config-$name_of_folder" \
        "C:\\$name_of_folder" 'C:\empty' &
    programs="$programs $!"
    window=
    for _ in $(seq 80); do
        for found in $(xdotool search --onlyvisible --name 'Ferro Commander' || true); do
            case " $windows " in *" $found "*) ;; *) window=$found ;; esac
        done
        [ -n "$window" ] && break
        sleep 0.25
    done
    [ -n "$window" ] || { echo "there is no window for $name_of_folder"; exit 1; }
    windows="$windows $window"
done
sleep 1
# shellcheck disable=SC2086 # These are two numbers.
set -- $windows
xdotool windowmove "$1" 0 0
xdotool windowmove "$2" 640 0
sleep 1
go() {
    while [ $# -gt 0 ]; do
        xdotool mousemove "$1" "$2"
        sleep 0.2
        shift 2
    done
}
xdotool windowfocus "$1"
go 50 180 60 185
xdotool mousedown 1
sleep 0.5
go 70 190 80 200 110 220 300 300 600 300 660 300 700 300 720 300
import -window root "$pictures/$name-dragging.png"
xdotool mouseup 1
sleep 1
import -window root "$pictures/$name-dropped.png"
# The button that copies, in the window that asks.
go 1190 340 1191 346
xdotool click 1
sleep 1
[ "$(cat "$drive/to/dragged.txt")" = dragged ]
[ "$(cat "$drive/from/dragged.txt")" = dragged ]
# shellcheck disable=SC2086
kill $programs
echo 'The package works.'

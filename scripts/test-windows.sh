#!/bin/sh
# Starts the program of the Windows package in Wine that claims to be Windows 7,
# and copies a file with it. Needs Wine (with 32-bit support for i686), Xvfb,
# xdotool, ImageMagick and unzip.
#
# Usage: test-windows.sh PACKAGE.zip [FOLDER FOR PICTURES]
set -eu
package=$(realpath "$1")
name=$(basename "$package" .zip)
work=$(mktemp -d)
pictures=$(realpath "${2:-$work}")

# A Wine and a screen of its own, which are gone afterwards.
export WINEPREFIX="$work/wine" WINEDEBUG=-all WINEDLLOVERRIDES='mscoree=;mshtml='
Xvfb -displayfd 3 -screen 0 1280x800x24 3> "$work/display" 2> /dev/null &
screen=$!
trap 'wineserver -k || true; kill $screen; rm -rf "$work"' EXIT
while [ ! -s "$work/display" ]; do sleep 0.1; done
DISPLAY=:$(cat "$work/display")
export DISPLAY
wineboot --init > /dev/null 2>&1
wine winecfg -v win7 > /dev/null 2>&1
wine cmd /c ver 2> /dev/null | grep 'Windows 6.1'

unzip -q "$package" -d "$work"
drive=$WINEPREFIX/drive_c
mkdir "$drive/left" "$drive/right"
echo content > "$drive/left/file.txt"
wine "$work/$name/ferrocmd.exe" --config 'C:\config' 'C:\left' 'C:\right' &
program=$!
window=
for _ in $(seq 80); do
    window=$(xdotool search --onlyvisible --name 'Ferro Commander' || true)
    [ -n "$window" ] && break
    sleep 0.25
done
[ -n "$window" ] || { echo 'there is no window'; exit 1; }
press() {
    for key in "$@"; do
        xdotool key "$key"
        sleep 0.5
    done
}
sleep 1
xdotool windowfocus "$window"
press ctrl+comma
import -window root "$pictures/$name-settings.png"
press Escape ctrl+a F5 Return
sleep 1
import -window root "$pictures/$name.png"
press ctrl+h ctrl+q
wait $program
[ "$(cat "$drive/right/file.txt")" = content ]
grep -q '"show_hidden": true' "$drive/config/settings.json"
echo 'The package works.'

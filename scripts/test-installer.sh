#!/bin/sh
# Installs, updates and removes the program in Wine that claims to be Windows 7, with and
# without questions. Needs the same as `test-windows.sh`, and `build-installer.sh` for an
# older version. `test-installer.ps1` tests it on a real Windows.
#
# Usage: test-installer.sh INSTALLER-setup.exe [FOLDER FOR PICTURES]
#
# The zip with the same files has to be next to it.
set -eu
installer=$(realpath "$1")
name=$(basename "$installer" -setup.exe)
scripts=$(realpath "$(dirname "$0")")
work=$(mktemp -d)
pictures=$(realpath "${2:-$work}")
case $name in *x86_64) arch=x86_64 programs='Program Files' ;; *) arch=i686 programs='Program Files (x86)' ;; esac

# A Wine and a screen of its own, which are gone afterwards. It must not copy the menu to the
# desktop of this computer.
export LC_ALL=C.UTF-8
export WINEPREFIX="$work/wine" WINEDEBUG=-all WINEDLLOVERRIDES='mscoree=;mshtml=;winemenubuilder.exe='
Xvfb -displayfd 3 -screen 0 1280x800x24 3> "$work/display" 2> /dev/null &
screen=$!
trap 'wineserver -k || true; kill $screen; rm -rf "$work"' EXIT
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
unzip -q "${installer%-setup.exe}.zip" -d "$work"
files=$work/$name

drive=$WINEPREFIX/drive_c
user=$(find "$drive/users" -mindepth 1 -maxdepth 1 -type d ! -name Public)
all_folder="$drive/$programs/Ferro Commander"
own_folder="$user/AppData/Local/Programs/Ferro Commander"
all_menu='ProgramData/Microsoft/Windows/Start Menu/Programs/Ferro Commander.lnk'
own_menu='AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Ferro Commander.lnk'
all_desktop=$drive/users/Public/Desktop
key='Software\Microsoft\Windows\CurrentVersion\Uninstall\Ferro Commander'
case $arch in x86_64) view=/reg:64 ;; *) view=/reg:32 ;; esac

fail() {
    import -window root "$pictures/$name-installer-failed.png"
    echo "$*"
    exit 1
}
# NSIS wants folders without quotes, even with spaces. So these are several arguments.
setup() {
    wine "$installer" "$@" 2> /dev/null
}
# The uninstaller goes on as a copy of itself, unless it is told where it is.
remove() {
    folder=$1
    shift
    # shellcheck disable=SC2046
    wine "$folder/uninstall.exe" "$@" _?=$(winepath --windows "$folder" 2> /dev/null) \
        2> /dev/null || return
    rm "$folder/uninstall.exe"
    rmdir "$folder"
}
value() {
    wine reg query "$1\\$key" /v "$2" $view 2> /dev/null | tr -d '\r' \
        | sed -n "s/^ *$2 *REG_[A-Z]* *//p"
}
# The same files as in the zip, and the program works there.
is_complete() {
    diff --recursive "$files" "$1" > "$work/difference" || true
    [ "$(cat "$work/difference")" = "Only in $1: uninstall.exe" ] || fail "$(cat "$work/difference")"
    wine "$1/ferrocmd.exe" --plugins --config 'C:\config' 2> /dev/null > "$work/plugins"
    [ "$(wc -l < "$work/plugins")" = "$(find "$files/plugins" -type f | wc -l)" ] \
        || fail "$(cat "$work/plugins")"
}
# Everything on the drive, and what Windows knows. It writes the time to a few places.
state() {
    wineserver -w
    find "$drive" ! -path '*/Temp/*' ! -path "$drive/config*" ! -name Programs | sort
    grep -h -i -A 12 'ferro' "$WINEPREFIX"/*.reg || true
}
window() {
    for _ in $(seq 80); do
        xdotool search --onlyvisible --name "$1" > /dev/null 2>&1 && break
        sleep 0.25
    done
    xdotool search --onlyvisible --name "$1" > /dev/null || fail "there is no window “$1”"
    sleep 1
}
picture() {
    import -window root "$pictures/$name-installer-$1.png"
}

mkdir -p "$user/AppData/Roaming/Ferro Commander" "$drive/config"
echo '{}' > "$user/AppData/Roaming/Ferro Commander/sites.json"
state > "$work/before"

echo 'An update of an older version for everybody'
mkdir -p "$work/old/plugins"
echo old | tee "$work/old/ferrocmd.exe" "$work/old/old.txt" > "$work/old/plugins/old.dll"
"$scripts/build-installer.sh" "$work/old" "$arch" 0.9.0 "$work/old-setup.exe"
wine "$work/old-setup.exe" /S /AllUsers 2> /dev/null
[ "$(value HKLM DisplayVersion)" = 0.9.0 ]
[ -e "$all_folder/plugins/old.dll" ]
setup /S /AllUsers
is_complete "$all_folder"
number=${name#ferro-commander-}
[ "$(value HKLM DisplayVersion)" = "${number%%-*}" ]
[ -e "$drive/$all_menu" ]
[ ! -e "$all_desktop/Ferro Commander.lnk" ]

echo 'Entries that the user has removed or added stay that way'
mv "$drive/$all_menu" "$all_desktop"
setup /S /AllUsers
[ ! -e "$drive/$all_menu" ]
[ -e "$all_desktop/Ferro Commander.lnk" ]

echo 'Another folder'
setup /S /AllUsers '/D=C:\Other' folder
is_complete "$drive/Other folder"
[ ! -e "$all_folder" ]
[ "$(value HKLM InstallLocation)" = 'C:\Other folder' ]

echo 'Nothing changes while the program runs'
wine "$drive/Other folder/ferrocmd.exe" --renderer software --config 'C:\config' 'C:\' 'C:\' 2> /dev/null &
program=$!
window 'Ferro Commander'
if setup /S /AllUsers; then fail 'it was replaced while it was running'; fi
if remove "$drive/Other folder" /S; then fail 'it was removed while it was running'; fi
is_complete "$drive/Other folder"
xdotool key ctrl+q
wait $program

echo 'Nothing remains but the settings'
remove "$drive/Other folder" /S
state > "$work/after"
diff "$work/before" "$work/after"

echo 'Only for the user'
setup /S /CurrentUser
is_complete "$own_folder"
[ "$(value HKCU InstallLocation)" = "$(winepath --windows "$own_folder" 2> /dev/null)" ]
[ -e "$user/$own_menu" ]
[ ! -e "$all_folder" ]
remove "$own_folder" /S
state > "$work/after"
diff "$work/before" "$work/after"

echo 'With questions'
setup &
window 'Ferro Commander Setup'
picture users
xdotool key Return
sleep 1
picture folder
xdotool key Return
sleep 1
# The icon on the desktop is the last of the list.
xdotool key Down Down space
sleep 0.5
picture components
xdotool key Return
for _ in $(seq 120); do
    [ -e "$all_desktop/Ferro Commander.lnk" ] && break
    sleep 0.25
done
sleep 1
picture finish
# The program starts at the end.
xdotool key Return
for _ in $(seq 80); do
    [ -e "$user/AppData/Roaming/Ferro Commander/settings.json" ] && break
    xdotool search --onlyvisible --name '^Ferro Commander$' > /dev/null 2>&1 && break
    sleep 0.25
done
sleep 2
picture started
xdotool key ctrl+q
sleep 1
is_complete "$all_folder"
[ -e "$all_desktop/Ferro Commander.lnk" ]
wine "$all_folder/uninstall.exe" 2> /dev/null &
window 'Ferro Commander Uninstall'
xdotool key Down space
sleep 0.5
picture uninstall
xdotool key Return
for _ in $(seq 80); do
    [ -e "$all_folder" ] || break
    sleep 0.25
done
sleep 1
picture uninstalled
xdotool key Return
wineserver -w
[ ! -e "$user/AppData/Roaming/Ferro Commander" ] || fail 'the settings are still there'
grep -v 'Ferro Commander' "$work/before" > "$work/before-without"
state > "$work/after"
diff "$work/before-without" "$work/after"
echo 'The installer works.'

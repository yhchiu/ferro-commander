#!/bin/sh
# Makes the installer for Windows from a folder with the files of the program, on Linux.
# `build-windows.sh` calls it.
#
# Usage: build-installer.sh FOLDER x86_64|i686 VERSION INSTALLER.exe
#
# Needs Wine, for the compiler of NSIS, and curl and unzip to get it. See ADR 0010.
set -eu
files=$(realpath "$1")
arch=$2
number=$3
installer=$(realpath "$4")
cd "$(dirname "$0")/.."

tools=$PWD/target/win7
mkdir -p "$tools"
version=3.13
sum=ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8
package=$tools/nsis-$version.zip
if [ ! -e "$package" ]; then
    curl --fail --silent --show-error --location --output "$package.new" \
        "https://downloads.sourceforge.net/project/nsis/NSIS%203/$version/nsis-$version.zip"
    mv "$package.new" "$package"
fi
echo "$sum  $package" | sha256sum --check --quiet
unzip -o -q "$package" -d "$tools"

# What the uninstaller removes: these files, and never anything else.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(
    cd "$files"
    find . -mindepth 1 -type f -printf 'Delete "$INSTDIR/%P"\n' | sort
    # The inner folders first.
    find . -mindepth 1 -type d -printf 'RMDir "$INSTDIR/%P"\n' | sort -r
) | tr / '\\' > "$work/removal.nsh"

export LC_ALL=C.UTF-8 WINEPREFIX="$tools/wine" WINEDEBUG=-all WINEDLLOVERRIDES='mscoree=;mshtml='
wineboot > /dev/null 2>&1
windows() {
    winepath --windows "$1" 2> /dev/null
}
wine "$tools/nsis-$version/makensis.exe" /V2 /WX /INPUTCHARSET UTF8 \
    "/DFILES=$(windows "$files")" "/DREMOVAL=$(windows "$work/removal.nsh")" \
    "/DSIZE=$(du --summarize --apparent-size --block-size=1024 "$files" | cut -f 1)" \
    "/DNUMBER=$number" "/DARCH=$arch" "/DOUTPUT=$(windows "$installer")" \
    "$(windows packaging/windows/installer.nsi)" 2> /dev/null | tr -d '\r'
[ -e "$installer" ]

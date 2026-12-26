#!/bin/sh
# Makes the page of a release on GitHub with the packages, their checksums and what is new.
#
# Usage: publish-release.sh v1.2.3 FOLDER           for a tag that is there
#        publish-release.sh v1.2.3 FOLDER COMMIT    also makes the tag
#
# Needs `gh`, and the right to change the repository.
set -eu
tag=$1
folder=$(realpath "$2")
commit=${3:-}
scripts=$(realpath "$(dirname "$0")")
notes=$(mktemp)
trap 'rm -f "$notes"' EXIT
"$scripts/release-notes.sh" "$tag" > "$notes"

version=${tag#v}
version=${version%%-*}
cd "$folder"
windows=ferro-commander-$version-windows
set -- "$windows-x86_64-setup.exe" "$windows-x86_64.zip" "$windows-i686-setup.exe" \
    "$windows-i686.zip" "ferro-commander_${version}_amd64.deb"
# Stops if one is not there.
sha256sum -- "$@" > SHA256SUMS

case $tag in *-*) kind=--prerelease ;; *) kind=--latest ;; esac
if [ -n "$commit" ]; then place=--target=$commit; else place=--verify-tag; fi
gh release create "$tag" "$place" "$kind" --title "Ferro Commander ${tag#v}" \
    --notes-file "$notes" -- "$@" SHA256SUMS

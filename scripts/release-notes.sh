#!/bin/sh
# Prints the text for the page of a release, from CHANGELOG.md. Stops if the tag, the version
# of the program and the changelog do not fit together.
#
# Usage: release-notes.sh v1.2.3
#        release-notes.sh v1.2.3-rc.1    a release for testing
set -eu
tag=$1
cd "$(dirname "$0")/.."

fail() {
    echo "$*" >&2
    exit 1
}
echo "$tag" | grep -qxE 'v[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?' \
    || fail "$tag has to look like v1.2.3 or v1.2.3-rc.1"
version=${tag#v}
version=${version%%-*}
number=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
[ "$version" = "$number" ] || fail "$tag is not for the version of the program, which is $number"
changes=$(awk -v heading="## $version " '
    index($0, "## ") == 1 { is_wanted = index($0, heading) == 1; next }
    is_wanted
' CHANGELOG.md)
[ -n "$changes" ] || fail "CHANGELOG.md says nothing about $version"

[ "$tag" = "v$version" ] || echo 'This release is only for testing.'
echo "$changes"
cat << EOF

## Downloads

| System | File |
|--------|------|
| Windows 7 or later, 64 bit | \`ferro-commander-$version-windows-x86_64-setup.exe\`, or the \`.zip\` without installation |
| Windows 7 or later, 32 bit | \`ferro-commander-$version-windows-i686-setup.exe\`, or the \`.zip\` without installation |
| Debian 10, Ubuntu 20.04 and their relatives or later, 64 bit | \`ferro-commander_${version}_amd64.deb\` |

The files are not signed, so Windows warns before it starts the installer: “More info”
leads to “Run anyway”. \`SHA256SUMS\` has the checksums of all files.

[Older changes](https://github.com/yhchiu/ferro-commander/blob/$tag/CHANGELOG.md) ·
[README](https://github.com/yhchiu/ferro-commander/blob/$tag/README.md) ·
[正體中文說明](https://github.com/yhchiu/ferro-commander/blob/$tag/README.zh-TW.md)
EOF

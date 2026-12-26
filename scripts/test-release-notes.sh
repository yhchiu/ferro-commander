#!/bin/sh
# Tests `release-notes.sh`, and that the changelog knows the current version.
set -eu
cd "$(dirname "$0")/.."

fail() {
    echo "release-notes.sh: $*" >&2
    exit 1
}
number=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
notes=$(scripts/release-notes.sh "v$number")
echo "$notes" | grep -q "^| .*ferro-commander_${number}_amd64.deb" || fail 'the downloads are missing'
[ "$(echo "$notes" | grep -c '^## ')" = 1 ] || fail 'other versions are in it'
scripts/release-notes.sh "v$number-rc.1" | grep -q 'only for testing' || fail 'it is for testing'
for tag in "$number" "v$number-beta" "v$number.1" v0.0.1 v0.0.1-rc.1 vnext; do
    if scripts/release-notes.sh "$tag" > /dev/null 2>&1; then fail "it has accepted $tag"; fi
done

# Neither a version without a text, nor one that only starts the same.
copy=$(mktemp -d)
trap 'rm -rf "$copy"' EXIT
mkdir "$copy/scripts"
cp scripts/release-notes.sh "$copy/scripts"
printf '[workspace.package]\nversion = "1.2.3"\n' > "$copy/Cargo.toml"
printf '## 1.2.30 (2020-01-01)\n\n- Something\n\n## 1.2.3 (2020-01-01)\n' > "$copy/CHANGELOG.md"
if "$copy/scripts/release-notes.sh" v1.2.3 > /dev/null 2>&1; then fail 'there is no text'; fi
echo '- Something else' >> "$copy/CHANGELOG.md"
"$copy/scripts/release-notes.sh" v1.2.3 | grep -q '^- Something else$' || fail 'the text is missing'
if "$copy/scripts/release-notes.sh" v1.2.3 | grep -q '^- Something$'; then fail 'the text is of 1.2.30'; fi

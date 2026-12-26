#!/bin/sh
# Tests `release-notes.sh` and `publish-release.sh`, without publishing anything, and that the
# changelog knows the current version.
set -eu
cd "$(dirname "$0")/.."

fail() {
    echo "releases: $*" >&2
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

# A `gh` that only writes down what it is told.
cat > "$copy/gh" << 'EOF'
#!/bin/sh
printf '%s\n' "$@" > "$GH_LOG"
while [ "$1" != --notes-file ]; do shift; done
cp "$2" "$GH_LOG.notes"
EOF
chmod +x "$copy/gh"
cp scripts/publish-release.sh "$copy/scripts"
publish() {
    GH_LOG=$copy/log PATH=$copy:$PATH "$copy/scripts/publish-release.sh" "$@"
}
files=$copy/files
mkdir "$files"
for name in windows-x86_64-setup.exe windows-x86_64.zip windows-i686-setup.exe windows-i686.zip; do
    echo "$name" > "$files/ferro-commander-1.2.3-$name"
done
if publish v1.2.3 "$files" 2> /dev/null; then fail 'one package is missing'; fi
[ ! -e "$copy/log" ] || fail 'it was published with a missing package'
echo deb > "$files/ferro-commander_1.2.3_amd64.deb"
publish v1.2.3 "$files"
[ "$(head -n 5 "$copy/log" | tr '\n' ' ')" = 'release create v1.2.3 --verify-tag --latest ' ] \
    || fail 'the tag has to be there'
sed '1,/^--$/d' "$copy/log" > "$copy/sent"
(cd "$files" && ls) | LC_ALL=C sort > "$copy/there"
LC_ALL=C sort "$copy/sent" | diff "$copy/there" - || fail 'other files are sent'
(cd "$files" && sha256sum --check --quiet SHA256SUMS) || fail 'the checksums are wrong'
[ "$(wc -l < "$files/SHA256SUMS")" = 5 ] || fail 'checksums are missing'
grep -q '^- Something else$' "$copy/log.notes" || fail 'the page has no text'
publish v1.2.3-rc.1 "$files" 0123abc
[ "$(head -n 5 "$copy/log" | tr '\n' ' ')" = 'release create v1.2.3-rc.1 --target=0123abc --prerelease ' ] \
    || fail 'the tag is to be made'

# 04. Releases

- `CHANGELOG.md` with every version so far
- A tag `v1.2.3` starts all checks, and then makes a release with the packages, a file
  `SHA256SUMS` and the part of the changelog for this version
- "Run workflow" in the Actions tab does the same without `git`, and makes the tag
- A tag `v1.2.3-rc.1` does the same as a release for testing, which is not shown as the latest
- `scripts/release-notes.sh` finds the text, and stops if the tag, the version of the program
  and the changelog do not fit together

Tests
- `release-notes.sh` with tags that fit and that do not
- `publish-release.sh` with a `gh` that only writes down what it is told: all files, their
  checksums, and nothing if one is missing
- A tag for testing: the downloads have the checksums of the page, and work

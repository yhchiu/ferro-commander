# Ferro Commander v1.9: checks and releases

Every push is checked, a tag for a version makes a page with downloads, and Windows gets an
installer. Comes before v2.0.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## Decisions

- **All checks before a release.** The workflow for releases calls the one for checks, and
  only publishes the packages that these checks have used. A tag that does not fit the
  version of the program stops at once
- **Little storage.** GitHub has a limit for files of workflows, and one set of packages has
  160 MB. A push only keeps what one job hands to another, for a day. Packages are kept if
  somebody starts the checks by hand, and for releases
- **NSIS for the installer.** See [ADR 0010](../../adr/0010-installer-with-nsis.md)
- **The zip stays.** It needs no installation, and is the one for USB drives
- **Nothing is signed.** A certificate that Windows trusts costs money every year, or needs an
  application at a foundation. Windows warns before it starts the installer, and the README
  says so. The checksums tell whether a download is complete, not who made it

## Limits

- No updates from within the program
- No packages for winget, Chocolatey or a repository for apt. They need releases first

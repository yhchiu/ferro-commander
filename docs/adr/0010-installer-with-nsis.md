# 0010. The installer for Windows is made with NSIS

Status: accepted

## Context

Windows only had a zip. Many people expect an installer with an entry in the start menu and
one that removes the program again. It has to run on Windows 7, for 32 bits as well, work
without administrator rights, speak Traditional Chinese, and be built on Linux like
everything else.

- **NSIS** has all of this, and is small. Its script is a language of its own
- **Inno Setup** is easier to write, but Traditional Chinese is not among its languages, only
  among the ones that others maintain
- **MSI** is what companies distribute with their tools. One package has one language, and
  another one needs a second package or a transform

## Decision

NSIS 3.13, from its own archive with a fixed checksum. `scripts/build-windows.sh` runs its
compiler with Wine, which the tests for the packages need anyway. The package of Ubuntu 24.04
is version 3.09. Other users of the computer can get higher rights from its installers if a
service of the system runs them (CVE-2025-43715 and CVE-2026-42171).

There is one installer for 64 and one for 32 bits, as there are two zips. Both have the same
files as the zip.

An update first runs the uninstaller of the version that is there. So nothing remains that
the new version does not have, and the knowledge about what to remove is in one place.

## Consequences

- Building packages for Windows needs Wine
- The installer is not signed, so Windows warns before it starts it
- The installer itself is a program for 32 bits. It has to ask for the 64-bit side of the
  registry and of the folder for programs

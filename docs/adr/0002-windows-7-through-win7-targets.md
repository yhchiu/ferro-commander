# 0002. Support Windows 7 through the `*-win7-windows-gnu` targets

Status: accepted

## Context

Since Rust 1.78 the regular Windows targets require Windows 10: the standard
library imports functions that Windows 7 does not export, so a program does not
even load. Staying on Rust 1.77 would freeze every dependency at old versions,
including the TLS and SMB code that needs security updates.

Rust also has the tier 3 targets `x86_64-win7-windows-gnu` and
`i686-win7-windows-gnu`, whose standard library avoids those functions. Tier 3
means no prebuilt standard library, so it must be compiled with `-Zbuild-std`.

## Decision

Build Windows releases for the win7 targets with the stable compiler,
`RUSTC_BOOTSTRAP=1` and `-Zbuild-std`. The same binary is for
every version since Windows 7.

Dependencies can still import newer functions. `scripts/check_win7_imports.py`
therefore compares each import of the built files with Microsoft's Win32
metadata, which records the first Windows version of every function, and fails
the build on anything newer than Windows 7.

Windows 8 moved a few functions of `ole32.dll` to `combase.dll`, and the
`windows` crates import them from there. Windows 7 only has the former, which
all later versions have too. The build script therefore makes a small import
library that names `ole32.dll` for `CoCreateFreeThreadedMarshaler`,
`CoTaskMemAlloc` and `CoTaskMemFree`, and puts it before all others. The cfg
`windows_slim_errors` keeps those crates from using the error information of the
Windows Runtime, which starts with Windows 8.

## Consequences

- `RUSTC_BOOTSTRAP` is confined to the Windows build script.
- Functions looked up at run time are invisible to the import check, so code
  that needs a newer function must look it up and handle its absence.
- The import check found functions that link-time optimization removes, so
  only release builds are certain to start on Windows 7.
- Tests run under Wine set to Windows 7. Wine has newer functions as well, so it
  shows that the program works, and the import check that Windows 7 has all
  that the program asks for when it starts. A real Windows 7 was not at hand.

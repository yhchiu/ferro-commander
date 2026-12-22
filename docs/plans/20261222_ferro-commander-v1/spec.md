# Ferro Commander v1

A cross-platform, dual-pane file manager written in Rust, taking
[Double Commander](https://github.com/doublecmd/doublecmd) as its reference
point and giving it a modern look.

## Hard requirements

| # | Requirement | How it is verified |
|---|-------------|--------------------|
| R1 | Runs on Debian 10 (glibc 2.28) | Built and smoke-tested inside a `debian:10` container |
| R2 | Runs on Windows 7 | Built for the `*-win7-windows-gnu` targets; every PE import is checked against Win32 metadata |
| R3 | Removable drives can be mounted and unmounted while the program runs | Tests against a real `udisksd` on Linux; Windows code path is import-checked |
| R4 | Network file systems are plugins | FTP and SMB ship as separately loaded libraries that use only the public plugin ABI |
| R5 | v1 ships FTP and Samba | Integration tests against `vsftpd` and `smbd` |
| R6 | GPL v3 | `LICENSE`, crate metadata |
| R7 | Modern appearance | Light and dark themes, HiDPI, vector icons |

## v1 feature scope

- Two panes, each with tabs, history, breadcrumb path bar and free-space gauge
- Keyboard-first operation using the Commander key map (Tab, Insert, F3-F8, ...)
- Copy, move, delete, trash, rename, new folder and new file, in a background
  queue with progress, pause, cancel and conflict resolution
- The same operations between any two file systems, local or remote
- Drive bar with hot-plug, mount, unmount and eject
- Connection manager whose form is generated from what each plugin declares
- File search by name and content, multi-rename tool, directory comparison
- Built-in viewer (text, hex, image) and text editor
- English and Traditional Chinese user interface

## Out of scope for v1

- NFS and cloud drives (the plugin ABI is designed to admit them later)
- Archive plugins (Double Commander's WCX), content plugins (WDX)
- Loading Total Commander / Double Commander binary plugins (WFX)
- macOS packages; the code should not prevent them

## Work breakdown

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task
and names the tests it needs.

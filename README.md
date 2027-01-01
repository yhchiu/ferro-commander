# Ferro Commander

English | [繁體中文](README.zh-TW.md)

A modern, cross-platform, dual-pane file manager written in Rust, in the spirit
of [Double Commander](https://github.com/doublecmd/doublecmd).

**Large files on servers, without copying them first:** play films, browse zip archives and read
long texts right from Samba, SFTP, FTP, NFS, WebDAV and S3. Playing films has to be turned on,
see [below](#what-it-does).

![Two panes with files, and drives and servers at the side](docs/images/main-en.png)

## What it does

- **Two panes** with tabs, a path bar, a quick filter, a list of visited
  folders and files that can be searched, and the keys that Commander users know.
  <kbd>F1</kbd> lists them all. If you like, both change folders together.
- **Favourites**: folders of this computer, on servers and in archives, with names of their
  own if you like, in the order that you drag them to. A double click on a tab lists them,
  and the arrow at the beginning of a path leads to them and to all drives and servers.
- **Copies, moves and deletes in the background**, with progress, pausing and a
  question when a file already exists, between any two places: also from one
  server to another. Interrupted copies can go on where they stopped, and copies
  can be verified by reading them again. Files can also be dragged to other programs
  and from them.
- **Every detail of files**: permissions, times and attributes of many items at once,
  also of everything inside folders. Copies keep them. Symbolic and hard links can be
  made. The trash shows what is in it, and puts things back to where they were. Hints tell
  all that is known about a file while the mouse rests on it.
- **Removable drives** appear when they are plugged in, and can be mounted,
  unmounted and ejected at the side. On Linux, encrypted ones (LUKS) are unlocked and
  locked there too.
- **Servers through plugins**: SFTP, FTP (with and without TLS), Samba or Windows
  shares (SMB 2 and 3), WebDAV, NFS (versions 3 and 4) and storage that is compatible
  with Amazon S3 come with it, and Google Drive, OneDrive and Dropbox through the
  program rclone. All but Samba and NFS can go through an HTTP or SOCKS5 proxy server.
  Passwords are only kept if you ask for it, in the keyring of
  the system. The settings install, turn off and remove plugins, and say what is wrong
  with those that cannot be used.
- **Films and music right from servers**: they play at once, without copying the file
  first, in VLC, mpv and other players that can open addresses. You can go to any place in
  them, VLC and mpv also get the subtitles next to a film, and short breaks of the
  connection do not matter. This is off at first. “Play films and music on servers without
  copying them” in the settings, under Network, turns it on. That starts an HTTP server
  inside Ferro Commander, which only this computer can reach, and which only gives the files
  that you play.
- **Archives like folders**: zip, 7z and tar with every usual compression, RAR, and with
  7-Zip also iso, cab, deb and many others. Files can be copied out of them, searched and
  viewed right in the archive, also on a server or in another archive. New archives can
  be made, with a password if you like, and zip archives can be changed in place. A test
  tells which files are damaged.
- **Tools**: search by name, content, size and date, also with regular
  expressions, with results that can be worked with like a folder; renaming many
  files with a preview, by rules that can be saved; a viewer for texts of any length,
  documents in Markdown, pictures (SVG as well) and bytes, also in the place of the
  other pane; a text editor that finds and replaces. Both show programs in colours.
  Other programs can take their places, and what they change in files of servers is
  uploaded again. Files open with the usual program, with another one that the system
  knows, or in the viewer if it can show them. On Windows, the menu of files also leads to
  the one of Windows Explorer. The names of files, with their times and sizes if you like,
  can be written into a text file.
- **Comparing**: folders can be synchronised in both directions or in one, also with
  servers and archives, and nothing happens before you have seen the plan. Two files
  are shown side by side, and differences between texts can be merged. Files that are
  there more than once are found by their contents.
- **Checksums**: calculated and verified in the formats of `sha256sum`, its relatives
  and SFV. Large files can be cut into parts and put together again.
- **Views**: with details, names only in several columns, or with thumbnails.
  Every tab remembers its own. The files of all subfolders can be shown in one
  list. Tabs can be locked, named and moved.
- **Everything as you left it**: the window comes back where it was, with all tabs. Those
  on servers wait until you want to connect. Every folder keeps the order that you chose
  for it. If you do not like that, turn it off.
- **A toolbar of your own** with commands, folders and other programs, which get
  the chosen files. Drag folders and programs there, and the buttons to where you want
  them. The keys of all commands can be changed.
- **Looks**: light and dark, sharp on every screen, in English and Traditional
  Chinese. Files have simple icons, or those of Windows Explorer or your Linux desktop. You
  can choose the fonts. Everything can be made larger, or only the texts in the viewer, the
  editor and the comparison (Ctrl and the mouse wheel).

![Two versions of a program side by side](docs/images/compare-en.png)

![Renaming many files with a preview](docs/images/rename-en.png)

## Systems

[All downloads](https://github.com/yhchiu/ferro-commander/releases), and
[what is new in each version](CHANGELOG.md):

| System | Oldest version | Package |
|--------|----------------|---------|
| Debian, Ubuntu and relatives, 64 bit | Debian 10 | `ferro-commander_*_amd64.deb` |
| Windows, 64 bit | Windows 7 | `ferro-commander-*-windows-x86_64-setup.exe`, or the `.zip`, which needs no installation |
| Windows, 32 bit | Windows 7 | `ferro-commander-*-windows-i686-setup.exe`, or the `.zip` |

The installer works for everybody on the computer, or without administrator rights only for
you. It replaces an older version and leaves your settings alone. It is not signed, so
Windows warns before it starts: “More info” leads to “Run anyway”. `SHA256SUMS` on the page
with the downloads has their checksums. To install without questions, use
`/S`, with `/AllUsers` or `/CurrentUser`, and `/D=C:\Some folder` at the end.

The Windows version runs on Windows Server 2012. For Windows 7 it was tested with
Wine set to that version, and each function it asks for when it starts is known
to exist there, but nobody has tried it on a real Windows 7 yet.

If there is a file `portable.txt` next to the program, it keeps everything in a folder
`settings` there, for example on a USB drive. It also runs from a disk that is only
for reading. Passwords always stay in the keyring of the computer.

OpenGL draws the window. Where it is missing, as in many virtual machines, the
program draws without it. `ferrocmd --renderer software` asks for that.

On Linux, UDisks2 does the mounting, and a Secret Service such as GNOME Keyring
keeps passwords. Neither is required for the rest.

RAR archives and rare formats are read by unrar or 7-Zip. The package for Windows has
7-Zip in it. On Linux, the program tells which command installs what is missing.

Google Drive, OneDrive and Dropbox need [rclone](https://rclone.org) 1.75.2 or later,
which does not come with this program and needs Windows 10 or later. If it is missing
or too old, the program tells how to install it. The rclone of most Linux distributions
is too old. You log in with the browser, where the services know rclone, not Ferro
Commander, and only the login is kept in the keyring. Google is going to turn off the
registration that all users of rclone share, so it is better to
[make your own](https://rclone.org/drive/#making-your-own-client-id), which is free.

On Windows, the programs of OneDrive, Dropbox and others keep a folder in which some
files are only in the cloud. Ferro Commander marks them with a small cloud and does not
download them for thumbnails. Before it searches in such files, calculates their checksums
or compares their contents, to find duplicates or to synchronise folders, it says how much
that would download, and can leave them out.

Some archives have to be copied or unpacked before the program can show what is in them,
such as RAR on a server or an archive in another one. It asks before it does that with
more than 100 MB, and before it changes a zip of that size on a server, which has to be read
and written again as a whole. Temporary files always leave a tenth of the disk free, up to
2 GB. The page "Temporary files" in the settings shows them, and can give them another folder
or a limit.

If something goes wrong inside the program, it writes a report to `crash.txt` in
the folder of its settings, usually `~/.config/ferro-commander` or
`%APPDATA%\Ferro Commander`, and says so at the next start. The report contains
no names of files, folders or servers, and is not sent anywhere.
It also says so if it had to end because the system had no memory left, and what it was
doing then. If the system stopped it for that reason, as Linux may do, it can only say
that it was stopped.

NFS servers trust the user numbers that computers tell them, and many only listen to
the ports that Linux reserves for root. For ordinary Linux users, such a server needs
the option `insecure` for the exported folder. Kerberos is not supported.

## Building

Install [Rust](https://rustup.rs); the right version is chosen by itself.

```bash
cargo build --workspace
```

```bash
FERRO_PLUGINS=target/debug cargo run -p ferro-commander
```

Packages end up in `dist`:

```bash
scripts/build-deb.sh
```

```bash
scripts/build-windows.sh x86_64
```

```bash
scripts/build-windows.sh i686
```

The first needs Docker, as it builds in Debian 10. The others run on Linux and
need MinGW-w64, Wine, curl, 7z, zip, unzip and `pip install pefile`.
[ADR 0002](docs/adr/0002-windows-7-through-win7-targets.md) tells how programs
for Windows 7 are possible with a current Rust.

## Checks

| Command | What it does | What it needs |
|---------|--------------|---------------|
| `scripts/check.sh` | Formatting, lints and all tests that need nothing else, also of the user interface | |
| `scripts/integration-tests.sh` | All protocols with real servers, also through proxy servers, and archives of other programs | Docker, and the programs that the script names |
| `scripts/large-files-tests.sh [PART]` | Measures memory, temporary files and network for files of 5 GB, on this computer and with real servers. The two above do the same with small files and the same limits | Docker, 22 GB of room and half an hour |
| `scripts/volume-tests.sh` | Mounting and unlocking with a real UDisks2 and disk images | root, udisks2, cryptsetup |
| `scripts/volume-tests-vm.sh [IMAGE]` | The same in a virtual machine with Debian 13, or the given image | Docker, QEMU |
| `scripts/drag-tests.sh x11` and `wayland` | Dragging files to another program and from it | Xvfb and xdotool, or sway, and Python with GTK 3 |
| `scripts/keyring-tests.sh` | Passwords with a real GNOME Keyring | gnome-keyring |
| `scripts/portal-tests.sh` | Asking the desktop portal for programs, with a stand-in for it | dbus-daemon |
| `scripts/test-deb.sh PACKAGE [IMAGE]` | Installs the package in a clean Debian 10, or the given image, loads its plugins and copies files with it, also out of an archive | Docker |
| `scripts/test-windows.sh PACKAGE` | Starts the Windows package in Wine set to Windows 7, loads its plugins, copies a file with it and opens a RAR archive | Wine, Xvfb, xdotool, ImageMagick |
| `scripts/test-installer.sh INSTALLER` | Installs, updates and removes the program in Wine | The same |
| `scripts/test-installer.ps1 FOLDER` | The same with both installers on a real Windows | A Windows that is thrown away afterwards |

GitHub runs them for every push, except those that need a virtual machine, a desktop or files
of 5 GB.

To make a release, raise the version in `Cargo.toml` and describe it in `CHANGELOG.md`. Then
open [Release](https://github.com/yhchiu/ferro-commander/actions/workflows/release.yml) in the
Actions tab, choose “Run workflow”, and enter a new tag such as `v1.2.3`. Pushing the tag does
the same. After all checks have passed, the packages appear among the
[releases](https://github.com/yhchiu/ferro-commander/releases). A tag such as `v1.2.3-rc.1`
makes one that is only for testing.

## How it is made

| Crate | Task |
|-------|------|
| [`crates/vfs`](crates/vfs) | What a file system is, and the one of this computer |
| [`crates/plugin`](crates/plugin) | The interface for plugins: C ABI, and tools for both sides |
| [`crates/core`](crates/core) | Copying, moving, deleting, searching, comparing, renaming |
| [`crates/volumes`](crates/volumes) | Drives: listing, mounting, ejecting |
| [`crates/app`](crates/app) | The window |
| [`crates/net`](crates/net) | What several network plugins need: certificates and proxy servers |
| [`crates/temporary`](crates/temporary) | Temporary files of the program and its plugins, and the room for them |
| [`crates/memory`](crates/memory) | Notices when there is no memory left, in the program and its plugins |
| [`plugins`](plugins) | The plugins that come with it, and an example |

[`docs/adr`](docs/adr) explains the larger decisions and
[the specification](docs/plans/20261222_ferro-commander-v1/spec.md) the scope of
the first version.

### Writing a plugin

A plugin is a shared library that adds a kind of file system. With Rust it is a
type that implements `ferro_plugin::Plugin`: a description, from which the
connection form is made, and a function that connects. The
[documentation of the crate](crates/plugin/src/lib.rs) has an example, and
[`plugins/memory`](plugins/memory) is a complete one. Other languages can use the
[C ABI](crates/plugin/src/abi.rs) directly.

Install the library in the settings, which copy it to
`~/.config/ferro-commander/plugins`, or `%APPDATA%\Ferro Commander\plugins` on
Windows. `ferrocmd --plugins` lists all plugins and what is wrong with them. A
plugin can do everything the program can, so only install those you trust.

## License

Copyright (C) Yu-Hsiung Chiu

Ferro Commander is free software: you can redistribute it and/or modify it under
the terms of the [GNU General Public License, version 3](LICENSE). It comes with
absolutely no warranty.

# 0003. File-system plugins use a small C ABI with JSON metadata

Status: accepted

## Context

Double Commander gets its breadth from plugins: a network protocol is a library
in a folder, not part of the program. We want the same, for FTP and Samba now
and NFS and cloud drives later. Rust has no stable ABI, so a plugin cannot
simply share Rust traits with the host.

Options considered:

- **WFX compatibility** (the Total Commander interface) is ANSI-era, copies
  whole files only, and is built around modal callbacks. It cannot stream
  between two remote file systems.
- **WebAssembly** sandboxes plugins, but every host build would have to carry a
  runtime, and existing protocol libraries need porting to its socket API.
- **A separate process per plugin** isolates crashes, at the cost of copying all
  file data between processes and per-platform process management.
- **A C ABI in a shared library** is what users of such programs already know.

## Decision

A plugin is a shared library exporting one function, `ferro_plugin_entry`, that
returns a table of function pointers. Metadata calls (list, stat, rename, ...)
carry JSON in a single `call` function; file contents move through raw buffers
in `open`, `read`, `write` and `close`.

Memory is always freed by the side that allocated it. Tables start with their
own size, so later versions can append members. Panics never cross the boundary.

The first member added this way, in version 1.2, is `connect_asking`. It gives the
plugin a second table with which it can ask the user something while it connects,
such as whether to trust a server or for a code from a phone. A question carries its
texts and fields, so the host still knows nothing about protocols. Plugins without
the member are connected with `connect`, and a new plugin in an old host finds
nobody to ask, which it must treat like an answer of "no".

Version 1.6 added members to that second table in the same way. With `browse`, a plugin
opens a page in the browser and waits for what happens there. With `keep`, it hands over
secrets for the next connection, also later as long as the session exists. See
[ADR 0008](0008-login-in-the-browser.md).

Version 1.3 added `open_file`, with which a plugin opens a file, such as an archive,
instead of connecting to something. See [ADR 0006](0006-archives-as-file-systems.md).

Version 1.9.4 added members to the table that the plugin gets from the host. With them, a
plugin asks where temporary files go, and whether there is room for them, before it writes any.
In an older host it decides on its own. See
[ADR 0011](0011-room-for-temporary-files.md). A library also has its own allocator, so the
SDK puts one into each plugin that calls `memory_missing` when there is no memory left. The
host then notes that down before the program ends.

The table also names the version of the interface. It only changes if older members
change their meaning, and then a host refuses the plugin and says which side is too
old. Before a library is loaded, which runs code, the host reads its headers: it must be
complete and made for this system and processor.

A plugin declares the fields of its connection form in its manifest. The host
has no knowledge of any specific protocol.

Rust plugins implement the ordinary `Vfs` trait and call `export_plugin!`.

## Consequences

- Plugins can be written in any language that can produce a C library.
- Plugins run with the full rights of the program. Only install trusted ones.
- Libraries are never unloaded, because Rust thread-locals make that unsafe.

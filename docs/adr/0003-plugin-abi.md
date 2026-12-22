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

A plugin declares the fields of its connection form in its manifest. The host
has no knowledge of any specific protocol.

Rust plugins implement the ordinary `Vfs` trait and call `export_plugin!`.

## Consequences

- Plugins can be written in any language that can produce a C library.
- Plugins run with the full rights of the program. Only install trusted ones.
- Libraries are never unloaded, because Rust thread-locals make that unsafe.

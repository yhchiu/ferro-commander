# 02. VFS core and the local file system

`VPath`, `Entry`, `VfsError`, the `Vfs` trait, and `LocalFs` for Linux and
Windows.

Tests
- Unit: path normalisation; lossless name mapping for arbitrary bytes
- Integration: `LocalFs` against temporary folders, including non-UTF-8 names

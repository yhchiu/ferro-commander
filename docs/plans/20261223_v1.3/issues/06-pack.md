# 06. New archives

- "Pack" (Alt+F5) puts what is chosen into a new zip, 7z, tar, tar.gz, tar.bz2, tar.xz or
  tar.zst archive, by default in the folder of the other pane. Names, times, permissions
  and links are kept. The originals can be deleted once the archive is complete
- The level of compression can be chosen, and a password for zip (AES-256) and 7z, which
  can hide the names as well. The type and the level are remembered, the password never
- Files are written while they are read, also to servers. Only 7z needs to go back to the
  beginning at the end, so that the archive is first written to a temporary file if it goes
  to a server
- The archive gets its name when it is complete. Until then, an archive that it replaces
  stays as it is, and a move deletes nothing. After an error or when it is cancelled,
  nothing is left
- All changes in an archive that belong to one job are made in one view of it, see
  [ADR 0006](../../../adr/0006-archives-as-file-systems.md)
- An archive that is in one of the folders that go into it is left out

Tests
- All types there and back, with all levels, passwords, links, large files, files that
  change meanwhile or break off, on this computer and on a pretended server
- `unzip`, `7z`, `tar` and `bsdtar` unpack what was packed
- Jobs with a pretended archive: failures at the very end, originals, verification
- The window, and packing to real servers

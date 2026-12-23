# 07. Changing archives

- Files can be copied and moved into a zip, deleted, renamed, edited, pasted and dropped
  there, and folders can be made, like anywhere else. This works on servers and in other
  archives as well
- "Pack" can add files to a zip that exists already, instead of replacing it
- Everything is written to a new file, which replaces the archive when it is complete. If
  anything fails or is cancelled, the archive stays as it was
- What is not changed is copied as it is: compressed and encrypted data, comments, times
  and fields that this program does not know
- New files in an encrypted archive are encrypted with the same password
- Changes by other programs to a file in a zip go back into it, after a question
- Archives of other types, those that consist of several files, and programs that unpack
  themselves can only be read. The program says so before anything is chosen
- All names of a multiple renaming are changed at once

Tests
- Everything that can be changed, alone and together, with a comparison of all bytes that
  have to stay
- Errors at every single step of writing leave the archive as it was
- `unzip`, `zip`, `7z`, `python3` and `bsdtar` accept archives of all kinds after they were
  changed
- The window: copying, moving, deleting, renaming, the editor, other programs, properties,
  archives in archives, passwords, and archives on real servers

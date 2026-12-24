# 01. Attributes of many items

- The dialog that shows what is known about files (Alt+Enter) also changes them: permissions
  with the special bits, the time, and on Windows and Samba the marks read-only and hidden
- It works for several items. A box that is different for them is undecided and stays so
  until the user decides it. Only what was decided changes, so that the rest is as different
  as before
- It can also change everything in the folders, or only the files or folders in them. A
  folder gets more permissions before everything inside changes, and loses them after that
- A failure does not stop the rest. A list at the end tells what is as before, and why.
  There is only a question if the connection is lost
- Links are left alone, because it would be something elsewhere that changes
- All changes in an archive take effect together
- `Caps::SET_MARKS` tells whether a file system has the marks. Plugins that are older than
  that never get them

Tests
- Failures among many items, a lost connection, folders that open first and close last,
  links, pipes, times before 1970
- The boxes and what can be typed
- All file systems keep what they were told: permissions, marks, times
- The dialog: one file, several files, a folder, a report of failures, Windows

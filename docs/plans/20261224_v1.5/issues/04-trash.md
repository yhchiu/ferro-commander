# 04. The trash

- “Trash” in the sidebar and in the menu shows what is in the trash of this user on all
  drives, with where it was and when it was deleted. The latest come first
- Items go back to where they were. The folder is created again if it is gone as well. If
  something else is there now, there is the same question as for moving
- Items can be looked at, and be deleted for good, one by one or all together. The program
  asks before it does that
- On Linux, this is the trash that all desktops share. On Windows, the program reads the
  notes in `$Recycle.Bin` itself: those of Vista to 8.1 and those of Windows 10 and later.
  It only looks at the folder of this user
- An item leaves the trash before its notes do. If something goes wrong in between, notes
  without an item stay, which nobody shows

Tests
- On Linux: two files with the same name, a name that is taken, a folder that is gone, links,
  deleting for good
- On Windows: notes of both versions, broken notes, notes with paths that lead elsewhere
- The page

# 01. Synchronising folders: comparing

- Compares two folders with everything in them, in the background. Each may be local, on a
  server or in an archive
- Files are the same if their times are, or, if the user wants that, if their contents are.
  Contents are only read if both files have the same size
- Times may differ by two seconds, because FAT keeps them in steps of two. If one of them
  is a whole minute, they may differ by a minute: some servers tell no more
- On servers that cannot keep the time of a file, a copy is always later than the original.
  With the same size it counts as the same
- The result is a plan: for each item, how the sides differ and what will be done
  - Both ways: what is newer or missing goes to the other side. If nobody can tell which
    one is newer, nothing happens until the user decides
  - Update: only what is newer or missing on one side, in one direction
  - Mirror: one side becomes like the other one. What the other one does not have is deleted
- The user can decide otherwise for each item. The plan stays possible: a folder is only
  deleted with everything in it, and a copy brings its folder along
- Whatever was not compared stays: hidden files, names that are excluded, and folders that
  cannot be read. The folders that they are in are not deleted either
- Names that differ in case only are one name if one of the sides says so
- Links are compared by where they lead, or like files if the other side cannot have them

Tests
- Every kind of difference with every direction, with folders in folders
- Rounded times at both ends of the tolerance
- Contents that differ while the times are the same, and the other way round
- Excluded and hidden files, folders and files that cannot be read, lost connections
- Servers without times, without write access, and with other rules for names
- Changing the plan, stopping, and folders that are in each other

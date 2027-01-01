# 09. The name of a new folder

The dialog for a new folder begins with an empty field. Now it begins with the name of the item at
the cursor, as in Double Commander.

- Files without their extension, because a folder cannot be called like a file next to it. Folders
  and names such as `.profile` as they are
- Everything is selected, so typing replaces it
- The field is empty at the way up "..", in an empty folder, and for new files

Tests
- End to end: names of files and folders, with Chinese characters, with several dots, typing
  another name, accepting the name, accepting one that is there already

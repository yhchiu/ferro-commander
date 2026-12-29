# 10. Files to ignore

- The settings have a list of patterns for files and folders that lists leave out, such as
  `Thumbs.db desktop.ini .DS_Store`. It is empty and switched off at first, and these three are
  there to be added
- A command shows and hides them, apart from hidden files. It is in the menu and can get a key
- The line below the list tells how many items are left out
- Lists, the flat view and the tree use it. Searches, comparing, synchronising, sizes of
  folders and all operations do not
- A folder with nothing but ignored files says so, instead of that it is empty

Tests
- Patterns for files and for folders, upper and lower case
- Copying, moving and deleting a folder with ignored files. Marking all does not mark them, and
  inverting does not either
- In the window: switching, the number in the line below, a new start
- 100 000 files with 50 patterns

# 09. The files of all subfolders in one list

A command that shows all files below a folder in one [mixed list](08-mixed-lists.md),
and back.

- Folders themselves are left out. Links to folders are items, and are not followed
- Files are hidden if a folder around them is
- The list is read in the background. The note about loading tells how many items
  there are so far, and Esc stops it
- Folders that cannot be read are counted at the bottom
- The list is read again after jobs and on request, but not whenever something
  changes on the disk or the tab is chosen, because that can take long
- Turning it off puts the cursor on the folder that has the current file

Tests
- An endless tree: reading stops when nobody wants the list
- Hidden and locked folders
- Turning it on and off, moving everything out, reading again

# 04. Finding duplicates

- Finds files below a folder that are there more than once, in the background. The folder
  may be local, on a server or in an archive
- First by size, so that most files are never read. Files of the same size are compared by
  a hash of their first 64 KiB and then by a hash of everything
- Hard links are other names of one file and no duplicates. Symbolic links are left out, and
  so are empty files
- The user can limit it by name and size, leave out folders and hidden files, ask for the
  same name too, or do without the contents, for example on a slow connection
- The files are listed in groups, the largest ones first. The user marks what is too much:
  one by one, or all but the newest, the oldest or the first one of each group. A group of
  which every file is marked is pointed out
- Nothing is deleted here. The list goes into the pane with its marks, where every command
  works on it, and deleting asks as always

Tests
- Files that differ at the start, at the end, or not at all, and are larger than one block
- Limits by name, size, folder and hidden files; the same name in other case
- Hard links and symbolic links are no duplicates
- Files and folders that cannot be read are counted and left out
- Marking by age and by hand, in the page and with the keyboard; deleting in the pane

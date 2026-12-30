# 20. Writing a list of files

A new command in the menu for tools writes the names of files into a text file, one line for
each. The names can be copied today, but nothing else about the files.

- It lists the marked items, or everything in the pane if nothing is marked. The order is the
  one of the pane, and a filter counts
- *Brief* has the names only. *Detailed* begins with the time, the size in bytes and the
  permissions, or the attributes on Windows. The name comes last, so that the columns are
  straight however long the names are. Columns are separated by tabs
- *Include subfolders* lists the files in folders as well, with their path from here. Without
  it, a folder is one line that ends with a separator
- The file goes to the folder of the other pane and has the name of the listed folder, as in
  `Reports.txt`. If nothing can be written there, this folder is offered. The user can change
  both
- It is written in the background with a progress, and can be stopped. If the file exists, the
  usual question comes. The list does not list itself
- Everything comes from the lists of folders, so it works on servers and in archives, and no
  file is opened or downloaded
- The text is UTF-8. On Windows it has the mark and the line ends that Notepad of Windows 7
  needs. A line break in a name is written as `\n`, so that each file has one line

Tests
- Both kinds of lines: folders, links, files without a time or permissions, names with line
  breaks and in other scripts, very large sizes
- Where the file goes: the other pane is an archive, a server, a list of results or read-only
- End to end: marked files, nothing marked, a filter, subfolders, an existing file, stopping,
  a list written into the listed folder, a server
- On real Windows: the line ends and the mark

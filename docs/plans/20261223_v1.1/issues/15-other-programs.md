# 15. Other programs to view and edit files

- Settings: a command line each for viewing and editing. Empty means the built-in
  one. The file is the last argument, or stands where `{file}` is. Quick view is
  always built in
- Files of servers are fetched into a private folder first. That is also how they
  are opened with Enter
- The program tells nothing about what it does, so the copy is watched. When it was
  changed, the user is asked whether to upload it, and again after each further
  change. Where the system does not tell about changes, this happens when the
  window gets the keyboard back
- Before uploading, the original is looked at again. If it is still as it was, it is
  replaced without another question, otherwise the usual question about a conflict
  appears
- The copies are deleted when the program ends, so changes that were not asked about
  yet keep the window open

Tests
- Command lines: spaces, quotation marks, places for the file
- Local files with spaces in the name, mistakes in the settings
- A file of a server: upload, no upload, several changes, a conflict

Changes between fetching a file and watching it, and while an upload is running, are
found by comparing once afterwards.

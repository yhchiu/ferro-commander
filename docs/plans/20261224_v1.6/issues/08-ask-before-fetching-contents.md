# 08. Ask before the contents of files are fetched

Searching in files, checksums and looking for duplicates read whole files, which fetches
those that are only in the cloud.

- Before that, the program says how many files and how much data that would be. The user can
  go on, leave these files out, or stop
- Files that were left out are mentioned in the result

Tests
- Counting, and leaving files out
- Each of the three in the window

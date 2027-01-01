# 01. Limits for tasks on this computer

A test does each task in a program of its own and fails if that needed too much. It runs with
all the others on Linux, with a file of 256 MiB.

- Copying with the comparison afterwards, splitting and putting together, checksums, searching
  in files, duplicates, synchronising by contents, comparing bytes
- Looking at a text: to the end, back, to the start, and searching all of it
- Archives as zip, tar.gz and 7z: making, testing, extracting, and looking at a text in them
- 32 MB of empty lines, and two texts of 32 MB that have little in common
- The test prints a table with everything that was needed

Tests
- The test fails if a job keeps what it has read, if something is unpacked into temporary files
  that need not be, and if a task crashes or does not end

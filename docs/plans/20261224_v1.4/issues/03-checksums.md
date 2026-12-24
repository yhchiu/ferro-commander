# 03. Checksums

- "Checksums" in the menu with tools calculates SHA-256, SHA-512, BLAKE3, SHA-1, MD5 or
  CRC-32 of the chosen files, and of those in chosen folders
- They can be saved in one list, or in a file next to each of them. The lists are those of
  `sha256sum` and its relatives, and SFV for CRC-32, so other tools can read them
- The result is shown as well, and can be copied
- "Verify checksums" reads such lists again. Lists of other tools and systems are fine
  too: with the kind of checksum in front of the name (BSD, OpenSSL), signed ones, names
  with backslashes, only the checksum, and other encodings
- With a single other file, it asks for the checksum that the file should have, such as
  one from a website
- Files that are different, missing or not readable are listed with the reason, and so are
  lines of a list that make no sense
- Both are jobs, so they show their progress, wait in the queue, and can be paused

Not included: SHA-3, SHA-224, SHA-384 and BLAKE2. Lines with these are reported as unknown,
and are never taken for another kind.

Tests
- Vectors from the documents that describe the algorithms
- Reading lists of all usual tools, and writing lists that are read again
- A changed byte, a missing file and strange lines are found
- Replacing old lists only after a question, files that cannot be read, archives
- The dialogs and the results in the window

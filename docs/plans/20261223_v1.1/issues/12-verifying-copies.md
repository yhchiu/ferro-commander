# 12. Verifying copies

A setting, off by default. After a file was written, it is read again and compared
with what was read from the original.

- The comparison is by a 128-bit checksum (XXH3), so that the original is not read
  twice. That matters for files on servers
- The data has to come from the drive. On Linux the file is written out and
  forgotten by the page cache before, on Windows it is opened without buffering.
  Servers are asked again over the network
- This happens before the copy gets its final name, and before the original is
  deleted when moving
- A copy that differs is deleted, and the error can be answered with "Try again",
  which copies all of it. The exception is a file that was there before and was
  only completed: it stays, and the question about it comes again
- When something is resumed, all of what is there is compared, not only the end
- The progress bar counts reading as much as writing

Tests
- A file system that changes one byte: copying, moving, overwriting, resuming
- A connection that breaks while the copy is read again
- Reading from the drive for lengths around blocks and sectors, also on Windows

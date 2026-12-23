# 01. FTP keeps the old file until the new one is in place

Some servers refuse to rename onto an existing file. For those, the plugin used
to delete the old file first, so a failure in between lost it. Now the old file
is renamed, replaced and only then deleted; a failure gives it its name back.

Tests
- Unit: every step refused, interrupted before and interrupted after the server
  did it. The old data stays, and an error names the file that has it
- Integration: the shared file system checks against a server that never renames
  onto a file

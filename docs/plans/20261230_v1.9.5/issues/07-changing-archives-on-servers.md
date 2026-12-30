# 07. Changing archives on servers

A zip on a server is fetched, changed and written again as a whole.

- Before that, the program says how much it moves: "The archive has 5.0 GB. Changing it moves
  10 GB in all". It asks from the same limit on as for copies of archives
- Files that were dropped one after the other within a few seconds are added in one go
- What was in the archive already is copied on the server if it can do that: SMB and NFS 4.2
  cannot be relied on for it, so this is only looked into and written down here

Tests
- The question for adding, deleting, renaming and saving from the editor
- Several files at once write one new archive. The old one stays if the connection breaks

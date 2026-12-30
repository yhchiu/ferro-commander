# 05. Closing archives

The history of a tab keeps each archive open in which the user has been. Its temporary files stay
until the tab is closed.

- The history only knows where the user was. Going back opens the archive again, with the
  password that is known already. Tabs of the last time do the same since 1.7
- An archive is closed when no tab shows it, no viewer or editor has a file from it, and no job
  reads it. Files that were opened with other programs do not count, because they are copies
- Going back quickly is common, so it only happens after a minute, or at once if room is needed
- An open archive on a Samba share, or on Windows, is in the way when it is deleted, moved or
  renamed, or the folder that it is in. Such a job closes it first
- If the archive is gone or was changed, the tab says so, and going back once more leads to the
  folder that it was in

Tests
- Three archives, one after the other: the room of the first is free after the minute
- Going back and forward, with a password, with a changed and with a deleted archive
- Deleting a folder on a Samba share right after its archives were looked at
- A job that is still reading, a viewer that is still open, two tabs with the same archive

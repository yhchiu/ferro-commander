# 03. Room for what was unpacked

In tar.gz, 7z with one block, rar and iso, a place can only be reached through all that comes
before it. So the program keeps what it has unpacked as soon as more than 64 MiB would have to be
unpacked again.

- The room comes from ticket 01, for as much as is really kept, not for the whole archive
- If there is none, the program goes on without it, and says so once below the list or in the
  viewer: "Going back takes long, because there is no room for 4.2 GB in …", with a link to the
  settings
- If room is needed for something else, contents that nobody is looking at go first
- Reading further can be stopped while the file is being filled

Tests
- No room from the beginning, and in the middle. What is read is the same in all cases
- Two files of one archive at the same time, one of them stopped
- The message is there once, in the list and in the viewer

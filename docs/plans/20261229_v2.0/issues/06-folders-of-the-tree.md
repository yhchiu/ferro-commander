# 06. Folders of the tree

What the tree knows, without its look.

- The tree begins at the root of the drive, server or archive of the active pane. It opens the
  way to the folder of that pane and leaves open what the user has opened
- The folders of one level are read when it is opened, in the background. Whether a folder
  has others in it is only known then, so all can be opened at first
- Changes in folders that are open are seen like those in lists. Servers are read again with
  the command for that
- Hidden folders follow the setting for lists. Links to folders are shown but not opened by
  themselves, so that no circle goes on for ever
- What cannot be read says why
- Trees of servers are forgotten when the connection is closed. A level with very many folders
  shows the first 10 000 and tells how many are missing

Tests
- Following a pane through folders, drives, servers and archives. Opening and closing. New,
  renamed and deleted folders
- Folders that cannot be read, links in a circle, a level with 100 000 folders
- A server that takes long does not stop anything else, and an answer that comes too late is
  not used

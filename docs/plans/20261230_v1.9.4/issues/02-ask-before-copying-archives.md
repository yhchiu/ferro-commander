# 02. Asking before whole archives are copied

7-Zip and unrar can only read files on this computer. So a rar or iso on a server is copied as a
whole before its names can be shown, and an archive in another one as well.

- From 100 MB on, the program asks: "To open this archive, 5.1 GB have to be copied to this
  computer first", with the folder and how much is free there. The settings can change the
  100 MB, or switch the question off
- If there is not enough room, it says so instead, and offers the settings for the folder
- While it copies, the pane shows how much is there already, and a button to stop
- Tabs of the last time, hints, thumbnails and quick view never start such a copy by themselves
- Searching in archives counts these copies in its question before it begins

Tests
- Below and above the limit, stopping, not enough room, archives with several parts
- That a copy is only made once for opening, viewing and extracting
- End to end: a rar and an iso on SMB, and a zip in a zip. Pictures of the question and of the
  progress in both languages

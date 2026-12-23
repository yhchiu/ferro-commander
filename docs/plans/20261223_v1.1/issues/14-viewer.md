# 14. Going through files in the viewer, and quick view

The viewer was split: `Sheet` is one file with everything that was read of it and
how to draw it, `Viewer` is the page around it.

- The left and right keys go to the previous and next file as the list shows them.
  Folders and pipes are left out. There are ends, it does not go around
- The pictures before and after are read as soon as the current file is there, one
  at a time, and only up to 32 MB
- Files that are only passed by are not read: with a key held down, reading starts
  after a short pause. Reading ends early when nobody waits for it anymore
- The cursor of the list is on the last file afterwards

Tests
- Text and pictures in turn, both ends, words being typed at the same time
- Pictures that were deleted after they were read beforehand

Quick view (Ctrl+Shift+Q)

- The pane that is not active makes room for the file under the cursor of the other
  one. When the other pane gets active, the view changes sides
- Reading starts 150 ms after the cursor stopped. Of files that are no text, only
  the first 256 KB are read to find that out, also in the viewer
- Folders are not read, there is only their name and time

Tests
- Text, picture, folder, a file that changes, changing sides, the keyboard after
  clicks in the view
- 100 steps through a folder of endless files: few are read, all are closed

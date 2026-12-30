# 04. The file under the cursor

Below the brief view, a line of its own tells about the item under the cursor: the name at the
left, and the size, the time of the last change and the attributes at the right. The number of
items and the free space stay in the line below it.

- Linux and servers with Unix permissions show these, as in `rw-r--r--`. Windows and Samba show
  the letters that Explorer uses, as in `RHA`
- A long name is shortened in the middle, so that its end with the extension stays. The other
  parts are never cut. If less than 80 points stay for the name, first the attributes and then
  the time are left out as a whole
- Folders have no size until it was counted. In mixed lists, the folder of the item belongs to
  the name
- The line is always there in this view, also in empty folders, so that nothing jumps. The
  items get 22 points less
- Everything comes from the list. Nothing is opened and no server is asked

Tests
- Shortening: short and long names, no extension, wide letters, letters of several characters
- What is left out in narrow panes, and that nothing is cut
- End to end: moving the cursor, marking, the way up, an empty folder, a server, an archive, a
  file that is only online
- Pictures in both languages, and in the smallest window

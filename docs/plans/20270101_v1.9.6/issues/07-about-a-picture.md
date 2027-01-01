# 07. More about the file below thumbnails

The brief view has a line below its list that tells more about the file at the cursor: its name,
size, time and rights. Thumbnails show only names as well, so they get the same line.

- It is the same line at the same place, and it follows the cursor
- The list is as much shorter. What was visible at the cursor stays visible when the view changes

Tests
- End to end: the line in all three views, for a file, a folder, a link and an empty folder; while
  the cursor moves; on a server
- The cursor is still in sight after going to the last item, in a low window as well
- Pictures in both themes

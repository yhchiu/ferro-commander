# 10. Drops from other programs

Files from Explorer, from the desktop and from other file managers can be dropped on the
toolbar as well. For that, the program has to know where they are dropped.

- The library for windows tells about files from outside, but not where they are. On Windows
  and X11, the system is asked. On Wayland, this program takes the files itself and knows it
- While files are above the window, the line in the toolbar shows where they go
- The place also counts for the panes. Until now, files went to the active pane, no matter
  where they were dropped. Now they go to the pane below the mouse, and into a folder of its
  list if they are dropped on one, as with files of the other pane

Tests
- Dropping on both panes, on a folder, on the toolbar and between both, with events that tell
  the place
- From another program on X11 and Wayland, as in the tests for dragging that there are
- On the real Windows of the checks: the place in the window, also at 150 %
- For the list of real computers: from Explorer, the desktop and the start menu, on 32 and 64
  bits

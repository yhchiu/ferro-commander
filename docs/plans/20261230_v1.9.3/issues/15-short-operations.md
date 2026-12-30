# 15. Seeing short operations

Copying or moving a few small files is over in no time, and it looks as if nothing had
happened. The progress is only shown after 0.4 seconds and goes away in the moment when the
operation ends. So most are never seen, and the others flash.

- The progress is there from the start. After the end it stays for 1.5 seconds, with a full bar,
  a green sign and what was done, as in "Copied 3 items to …"
- This is true for everything that has a progress: copying, moving, deleting, packing and
  extracting. Those that end with a message of their own, such as checksums, go away with it
- Nothing waits for it. The lists show the new files at once, the next operation starts, and
  the program can be closed
- What the user stops goes away at once. What was left out stays until it is closed, as now
- For the first two seconds, the progress lies over the lower edge of the panes, where the
  number of items and the free space are. Only longer operations take room from the panes, as
  now. Otherwise each small copy would move all names of the brief view into other columns, and
  back again
- With more than four, those that have ended make room first. Short messages appear above them

Tests
- How long each kind stays, with a clock for tests: short, long, stopped, with items left out,
  several in a row, more than four
- End to end: copying a small file in all views. No name moves, and the list has the file while
  the progress is still there. A long operation, and closing the window right after a short one
- Pictures in both themes and languages, and in the smallest window

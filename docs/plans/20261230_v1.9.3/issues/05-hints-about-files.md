# 05. Hints about files

Resting with the mouse on an item shows what the list knows about it: the whole name, the size
also in bytes, the times, the permissions or attributes, the owner and group, and the target of
a link.

- Only what is known has a line. A folder has a size if it was counted
- The hint appears after the same 0.4 seconds as others. It goes away when the mouse moves to
  another item, and with a click, a key or the wheel. There is none while something is dragged
  or renamed, and none next to a menu
- The hint is as wide as needed up to a limit. Longer names and targets continue in the next
  line. It never leaves the window and does not get in the way of clicks
- All views have it. What hints told before stays: the folder of an item in a mixed list, and
  what a file that is only online means
- The settings can turn it off. Then there are only the hints that there are now

Tests
- The lines for a file, a folder with and without a size, a link, a file that is only online,
  and an item of a server that tells little
- End to end: appearing, moving on, clicking, scrolling, dragging, menus, the setting
- Scrolling through 100 000 files with the mouse on the list takes as long as before
- Pictures in both themes and languages, with a very long name at the edge of the window

# 18. Changing keys in the window that lists them

F1 shows all commands, also those without keys. Every command has its keys at the
right.

- A click on keys waits for new ones instead of them, the plus sign for one more.
  A bin removes them, Escape or a click elsewhere ends the waiting
- Keys that are needed for the list or the filter are refused with the reason
- If other commands have the keys, the window asks before it takes them away. This
  is also asked if the usual keys of a command are restored
- Commands that are not as usual have a button to restore their keys. All of them
  can be restored at once, and this can be undone
- The field at the top finds commands by their names or their keys
- Changes count at once and are in `keys` of the settings, see ticket 17

Tests
- Giving, taking and restoring keys, without a window
- Every command is in the list once
- With the mouse and the keyboard: change, add, remove, refuse, the question,
  restore one or all, a new start

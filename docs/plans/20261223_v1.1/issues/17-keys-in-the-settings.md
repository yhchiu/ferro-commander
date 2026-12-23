# 17. Keys in the settings

`keys` in `settings.json` has the keys of commands that the user has changed, by the
names of the commands:

```json
"keys": {
    "Copy": ["F5", "Ctrl+Shift+C"],
    "Terminal": []
}
```

- Commands that are not there keep the usual keys, also those of later versions
- The first keys are what menus, tooltips and the bar at the bottom show
- What the user wants comes first: if a usual key is given to another command, the
  one that had it is without
- At the start and after every change, a message tells about commands that do not
  exist, keys that cannot be used, and keys that two commands should have. The first
  one gets them. Unknown commands stay in the file, they can be from a newer version
- Not possible are Escape, keys that move in the list, and letters and digits
  without Ctrl or Alt, because these start the filter
- "Ctrl" is the Command key on a Mac
- Viewer, editor and search have fixed keys of their own

This also corrects Shift+Delete on Windows. The library for windows reports it as
"cut", an old key for that, so the files were cut and not deleted. For the same
reason Ctrl+Insert and Shift+Insert are now keys for the clipboard on all systems.

Tests
- Reading and writing keys, changes, conflicts, unknown commands
- What the library for windows makes of the keys for the clipboard
- Changed keys in the window, in the list of keys and after a new start

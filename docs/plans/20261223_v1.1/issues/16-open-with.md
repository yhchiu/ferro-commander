# 16. Open with

Shift+Enter and the menus. A dialog lists the programs that the system knows for the
type of the file, then the others. Words in the field shorten the list. If nothing is
left, the text is run as a command line.

- Linux: types come from the names (`globs2`), programs from the `.desktop` files,
  preferences from the `mimeapps.list` files in the order of the standard. "Always"
  writes into the file of the user and leaves everything else in it. For names that
  say nothing, the start of the file decides whether it is a text
- Windows: the registry leads from the ending to classes, and from these to command
  lines. The arguments are passed on as they are written there, because some
  programs expect them without quotation marks. Programs from the store have no
  command line, and other programs must not change the usual one since Windows 8.
  For both there is a button for the dialog of the system
- macOS: only command lines

The parts that read what the system has are apart from those that understand it, so
that the latter are tested on every system.

Tests
- Types, parents of types, removed and hidden programs, preferences, changes of them
- Classes, the choice of the user, command lines with and without quotation marks
- The registry of the system itself, on Windows
- The dialog: keys, words, another usual program, missing programs, command lines

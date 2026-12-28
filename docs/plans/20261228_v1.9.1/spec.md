# Ferro Commander v1.9.1: favourites and menus of the system

Favourites can be anywhere and in any order, and are two clicks away from every tab. The
menu and the dialog of the system are there for what this program cannot do itself.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## Decisions

- **A favourite is a place like in the history.** The history already describes folders on
  servers and in archives, and knows how to connect again. Favourites use the same
  description
- **A saved connection can be a favourite, too.** Its first folder is not known before it is
  open for the first time, so its number is kept instead
- **Older settings stay readable, also backwards.** Folders of this computer are written like
  before. Version 1.9.0 only loses its settings if there is a favourite somewhere else
- **The menu of the system runs in the thread of the window.** Commands from other programs
  can go on after the menu is closed, and need a thread that is still there. The window does
  not draw while the menu is open, as it is while dragging files out of it
- **Only files of this computer** have a menu of the system, since other programs know
  nothing about servers and archives of this one

## Limits

- Linux has no menu that all programs share: each file manager has its own one, inside of its
  own window. "Show more options" is only there on Windows
- On Linux, the dialog for other programs belongs to the desktop portal. Where there is none,
  the button for it is not shown

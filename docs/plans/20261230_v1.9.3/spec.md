# Ferro Commander v1.9.3: more about files, and changing things in place

The window tells more about files without opening them, scroll bars can be seen, and
favourites and the toolbar can be changed where they are.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## What there is, and what is missing

As of 1.9.2.

| Wish | Today | Ticket |
|------|-------|--------|
| *Open with…* for folders | Nothing happens. The menu offers it, and the command ignores folders | [01](issues/01-folders-with-other-programs.md) |
| A clearer horizontal scroll bar in the brief view | There, but 2 points thin, and almost in the colour of the background | [02](issues/02-visible-scroll-bars.md) |
| A vertical scroll bar in the other views | The same bar with the same problem, so it seems to be missing | [02](issues/02-visible-scroll-bars.md) |
| The file under the cursor below the brief view | Missing. There is only the number of items and the free space | [04](issues/04-file-under-the-cursor.md) |
| Hints with all that is known about a file | Partly. Only names that are cut, and files that are only online | [03](issues/03-more-about-files.md), [05](issues/05-hints-about-files.md), [06](issues/06-words-of-windows.md) |
| Editing favourites | Partly. They can be added, removed and moved | [07](issues/07-editing-favourites.md) |
| Moving buttons of the toolbar | Only in the settings | [08](issues/08-moving-buttons.md) |
| Dropping folders and programs on the toolbar | Missing | [09](issues/09-new-buttons-from-lists.md), [10](issues/10-drops-from-outside.md) |
| Icons of programs in the toolbar | Missing. All programs have the same icon | [11](issues/11-icons-of-programs.md) |

Tickets 04 to 06 need 03, 06 needs 05, and 10 needs 09. The others can be done in any order.

Ticket 03 was the first one of v2.0. Hints show owners and creation times, which lists do not
know yet, and the columns of v2.0 need the same.

## Decisions

- **One look for all scroll bars.** They are part of the theme, so the settings, the viewer and
  long menus get the clearer ones as well. The bar is always there if there is something to
  scroll, not only while the mouse is near
- **The file has a line of its own below the brief view**, above the number of items and the
  free space. A pane of the usual window has 480 points. The size, time and permissions need
  about 240 of them, and the old line needs as much, or more while something is marked. One
  line for both leaves nothing for the name. Double Commander replaces the number of items with
  the name, and both with the totals as soon as something is marked
- **Hints come from what the list knows.** They need no reading, so they are the same on
  servers and in archives
- **Only Windows is asked for more, and only for files of drives in this computer.** Its text
  comes from parts of other programs that open the file. That happens in a thread of its own,
  so that one of them can hang without any effect on lists and icons. The owner comes the same
  way, because lists on Windows do not have it
- **Buttons move without another key.** Double Commander wants Shift to be held for that. A
  click stays a click, and Esc ends moving
- **Icons of programs in the toolbar do not depend on the choice for lists.** Someone who puts
  a program there looks for its icon. An icon chosen by the user still counts

## Double Commander

Looked up in its source, commit `5fdd7d6`.

- It has hints for files, and they are on at first. They show the name, a text that the user
  can define for patterns of names, and what Windows says through `IQueryInfo`. The user can
  choose one of both or their order, and how long hints stay
- It asks Windows in the thread of the window, so a slow answer stops everything
- On Linux, on servers and in archives, hints show the time, the size and the compressed size,
  but no permissions, owner or target of a link
- Texts for patterns of names are not planned here. They mostly make sense with its plugins
  for contents, which are not planned either

## Trials

- **Scroll bars.** With 6 points and the colour of texts at 55 %, the contrast with the
  background is 5.0 : 1 in the dark theme and 3.7 : 1 in the light one. Today it is 1.2 : 1 and
  1.1 : 1. In folders with many files the handle also needs a smallest length, or it is a dot
- **The line for the file.** One line for everything was tried in the usual window. The name
  had no room at all, and the size was cut

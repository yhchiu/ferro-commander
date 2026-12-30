# Ferro Commander v1.9.3: more about files, and changing things in place

The window tells more about files without opening them, scroll bars can be seen, names,
favourites and the toolbar can be changed where they are, and renaming many files and short
operations say what they have done. Places can be reached from the path bar, files can open in
the viewer, synchronising shows both sides next to each other, and the names of files can be
written into a list.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## What there is, and what is missing

As of 1.9.2.

| Wish | Today | Ticket |
|------|-------|--------|
| *Open with…* for folders | Nothing happens. The menu offers it, and the command ignores folders | [01](issues/01-folders-with-other-programs.md) |
| A clearer horizontal scroll bar in the brief view | There, but 2 points thin, and almost in the colour of the background | [02](issues/02-visible-scroll-bars.md) |
| A vertical scroll bar in the other views | The same bar with the same problem, so it seems to be missing | [02](issues/02-visible-scroll-bars.md) |
| Clearer scroll bars when synchronising folders and renaming many files | The same bar again | [02](issues/02-visible-scroll-bars.md) |
| The file under the cursor below the brief view | Missing. There is only the number of items and the free space | [04](issues/04-file-under-the-cursor.md) |
| Hints with all that is known about a file | Partly. Only names that are cut, and files that are only online | [03](issues/03-more-about-files.md), [05](issues/05-hints-about-files.md), [06](issues/06-words-of-windows.md) |
| Editing favourites | Partly. They can be added, removed and moved | [07](issues/07-editing-favourites.md) |
| Moving buttons of the toolbar | Only in the settings | [08](issues/08-moving-buttons.md) |
| Dropping folders and programs on the toolbar | Missing | [09](issues/09-new-buttons-from-lists.md), [10](issues/10-drops-from-outside.md) |
| Icons of programs in the toolbar | Missing. All programs have the same icon | [11](issues/11-icons-of-programs.md) |
| Renaming with a click, as in Explorer | Missing. F2 opens the field in the list | [12](issues/12-renaming-with-a-click.md) |
| What renaming many files has done | Only failures are told. After success, the page says "0 names change" | [13](issues/13-results-of-renaming.md) |
| The last values for renaming many files | Missing. Only rules that were saved with a name can be used again | [14](issues/14-last-values-for-renaming.md) |
| Seeing the progress of small files | Missing. What takes less than 0.4 seconds is never shown, and the rest goes away at once | [15](issues/15-short-operations.md) |
| One hint for folders and programs in the toolbar | There are two, one with the name and one with the path | [16](issues/16-one-hint-for-buttons.md) |
| A menu with the items of the sidebar at the symbol of the computer in the path bar | Missing. The symbol only leads to the top folder | [17](issues/17-places-in-the-path-bar.md) |
| Double clicks that open files in the viewer | Missing. They always start the program of the system | [18](issues/18-opening-in-the-viewer.md) |
| Two columns when synchronising folders | Missing. There is one column for the names of both sides | [19](issues/19-both-sides-of-synchronising.md) |
| Writing a list of files | Missing. Names and paths can only be copied | [20](issues/20-lists-of-files.md) |
| Long menus in small windows | Four menus are cut off and cannot scroll | [21](issues/21-long-menus.md) |
| Links to the website and for reporting bugs in *About* | Missing | [22](issues/22-links-in-about.md) |

Tickets 04 to 06 need 03, 06 needs 05, 10 needs 09, and 14 needs 13. The others can be done in
any order.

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
- **A click renames only what the user has chosen.** The cursor is always on an item, also in a
  folder that was just opened. Without this rule, the first click there could rename. The wait
  is half a second, the usual time for double clicks on Windows
- **Results of renaming stay on the page.** A short message in the corner would go away, and it
  has no room for the reasons of many files
- **Short operations do not move the lists.** The brief view has as many rows as fit. If the
  progress took room for a second, all names would change their places twice for each small file
- **The name decides what opens in the viewer.** The viewer can show any file as bytes, so
  "supported" needs a rule. Reading each file first would make double clicks slow on servers.
  Web pages and scripts are texts as well, but people open them for something else. So there are
  exceptions that can be seen and changed, not a hidden rule
- **Enter does the same as a double click.** Both are the command *Open*, and different results
  would be hard to explain
- **Both views for synchronising have the same rows.** Double Commander puts the name of each
  folder into a row of its own. Here such rows would be in the way of the keys that choose what
  happens, and the view could not change without losing the place
- **In a list of files, the name comes last.** Names have very different lengths, and Chinese
  ones take twice the room for each character, so nothing after them could be straight

## Double Commander

Looked up in its source, commit `5fdd7d6`.

- It has hints for files, and they are on at first. They show the name, a text that the user
  can define for patterns of names, and what Windows says through `IQueryInfo`. The user can
  choose one of both or their order, and how long hints stay
- It asks Windows in the thread of the window, so a slow answer stops everything
- On Linux, on servers and in archives, hints show the time, the size and the compressed size,
  but no permissions, owner or target of a link
- It can rename with a click as well. That is off at first and waits for a whole second
- Alt+F1 and Alt+F2 show a list of drives for the left and the right side, without other places
- Files open in its viewer if the user adds a rule for their ending. There is no single setting
- Synchronising has the name, size and date of both sides, with the direction between them
- It can save the columns of a list to a text file, separated by tabs. That is only for the view
  with columns and always takes the whole list, without subfolders
- Its tool for renaming begins with the last values, unless the settings say something else. For
  results, it can write a file with a line for each item, which is off at first
- Texts for patterns of names are not planned here. They mostly make sense with its plugins
  for contents, which are not planned either

## Trials

- **Renaming many files.** Five files were renamed with 1.9.2, once with a file that had been
  deleted in between. Both pages are as described in ticket 13
- **Scroll bars.** With 6 points and the colour of texts at 55 %, the contrast with the
  background is 5.0 : 1 in the dark theme and 3.7 : 1 in the light one. Today it is 1.2 : 1 and
  1.1 : 1. In folders with many files the handle also needs a smallest length, or it is a dot.
  The same change was tried on the pages for synchronising and renaming, and all three bars can
  be seen there in both themes
- **All other places that scroll.** They were looked up in the source. The lists, pages, dialogs
  and menus take the look of their bars from the theme, and nothing changes it later. Only the
  viewer and the comparison draw their own
- **Menus without a scroll bar.** In a window of 900 × 600 points, the menu *Go* for new buttons
  of the toolbar would need 791 points, 30 saved rules 963 and 30 hidden folders 1043
- **The line for the file.** One line for everything was tried in the usual window. The name
  had no room at all, and the size was cut

# 08. The order of each folder

- A click on a title is remembered for this folder. Every tab that goes there uses it, and
  other tabs that already show the folder change at the same time
- Folders without an order of their own use the [usual one](07-usual-order.md), not the one
  of the folder before
- "Usual order" in the menu of the titles and of the empty space forgets the order of this
  folder
- The settings can turn it off, and forget all orders at once. When it is off, an order
  belongs to its tab until the program ends, as today, and the orders that are known stay
  in the file
- Folders of servers and archives count too. They are told apart like in the history
- Search results and lists with all subfolders are not remembered. They begin with the
  order that the tab has, and a click only changes that list

`state.json` holds a list with the column by its name and the direction, the folder that was
used last at the top, at most 1000 of them. Using a folder means going there. Columns that
this version does not know count as no order, so that v2.0 can add columns, and a second one
to sort by.

The file is read at the start, because the first folder needs it, and written at the end if
something changed. If two windows are open, the one that ends last wins, like for the
history.

Tests
- The limit, the order in the list, unknown columns, a broken file
- A full file is read in a few milliseconds
- In the window: two tabs with the same folder, going to other folders and back, the usual
  order again, turning it off and on, forgetting all, mixed lists, archives, a new start,
  a portable program

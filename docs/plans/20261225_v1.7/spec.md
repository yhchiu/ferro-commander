# Ferro Commander v1.7: handling and memory

The list of files works with the mouse like other programs do, texts can be selected and
copied everywhere, and the program remembers how it was left. Comes before v1.9.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## What there is, and what is missing

As of 1.6.1.

| Wish | Today | Ticket |
|------|-------|--------|
| Widths of columns can be dragged, and are not saved | Missing. Widths are fixed, and narrow panes leave columns out | [03](issues/03-widths-of-columns.md) |
| Marking with Ctrl or Shift and the mouse | Partly. Ctrl marks single items. Shift starts at the cursor and moves it, so a second click only ever adds | [01](issues/01-marking-with-the-mouse.md) |
| A click elsewhere unmarks everything | Missing. Only a right click does that. Esc and Ctrl+D do it from the keyboard | [01](issues/01-marking-with-the-mouse.md) |
| Mark all files, invert the marks of files | Missing. The commands that exist include folders | [02](issues/02-marks-for-files-only.md) |
| Markdown in the viewer | Missing. It is shown as text with colors | [06](issues/06-markdown.md) |
| Menus for text fields | Missing in all of them. Password fields already refuse to copy | [04](issues/04-menus-of-text-fields.md) |
| Menus for texts that are only for reading | Missing. In the viewer, only what is on the screen can be selected, and scrolling it away ends the selection | [04](issues/04-menus-of-text-fields.md), [05](issues/05-selecting-text-in-the-viewer.md) |
| No copies that are too large | Not needed so far, since nothing beyond the screen can be selected. Needed with 05 | [05](issues/05-selecting-text-in-the-viewer.md) |
| Usual order of lists | Missing. New tabs are sorted by name | [07](issues/07-usual-order.md) |
| Size of the window, whether it is maximized | There, but cannot be turned off. A new size is lost if the window is maximized when it closes | [09](issues/09-place-of-the-window.md) |
| Place of the window | Missing | [09](issues/09-place-of-the-window.md) |
| All tabs with order, active one, lock, name and view | There for folders of this computer | [10](issues/10-tabs-that-wait.md) |
| Only the tabs on the screen are read | Missing. All tabs are read at the start | [10](issues/10-tabs-that-wait.md) |
| Tabs of missing folders stay | Missing. They go to the next folder above that exists | [10](issues/10-tabs-that-wait.md) |
| Tabs of servers stay | Missing. They are left out | [11](issues/11-tabs-on-servers.md) |
| Folders on the command line win | There, but the other tabs of that pane are gone after that | [10](issues/10-tabs-that-wait.md) |
| The order of each folder is remembered | Missing. The order belongs to the tab and goes along to other folders | [08](issues/08-order-of-each-folder.md) |

## Decisions

- **When files are written.** `settings.json` as before: when a setting changes, but never
  while a mouse button is down. What the program only takes note of (window, tabs, orders)
  is written when the program ends. If the system stops the program without closing its
  window, the notes of that run are lost
- **Where.** The window and the tabs stay in `settings.json`, where they have been since v1.
  The orders of folders are in `state.json` next to it, also for a portable program
- **Both memories are on** unless the user turns them off, because the window and the tabs
  have always been remembered
- **Start.** Only two folders are read: the active tab of each pane. A test counts them
- **Large texts.** At most 8 MB of text go to the clipboard at once. This is also what the
  editor can open. Double Commander stops at 1 MB, without a word

## Not in v1.7

- Choosing and arranging columns, and sorting by several of them (v2.0). Tickets 03 and 08
  leave room for both
- Groups of tabs with a name (v2.0)
- Dragging a frame around items to mark them

# 03. Widths of columns

- The lines between the titles of the detailed view can be dragged. Each one is about the
  column at its right, since the columns are lined up at the right edge. A double click
  gives that column its usual width again
- Each pane has widths of its own, for all of its tabs, until the program ends. Nothing is
  saved
- The name takes what the others leave. It keeps enough room to be read, so that no column
  can push it out
- Narrow panes leave columns out as before: first the extension, then the time. They come
  back when there is room. What the user added to a width does not push out a column. It is
  taken away first, and comes back too

For the columns that can be chosen in v2.0, the view stops naming its four columns one by
one. It gets a list of columns, each with its title, side, usual and smallest width, and
how important it is. One function divides a row for any such list, and titles and rows use
the same result. v2.0 then only has to change the list, and can save the widths with it.

Tests
- Dividing rows: usual widths look as before, changed ones, too wide ones, narrow panes,
  mixed lists, other lists of columns
- In the window: dragging a line, which does not sort. Double click. The other tab and the
  other pane. Usual widths after a new start
- 100 000 files scroll as fast as before

# 19. Both sides next to each other when synchronising

The list of differences has one column for names, and sizes and times for both sides. What is
missing on one side is hard to see.

- Two buttons in the header choose between the list as it is and one with two columns. The
  choice is remembered. At first it is the list as it is
- With two columns, the left and the right half have their own icon, name, size and time, and
  what will happen is between them. The headings are the paths of both folders
- A file that only one side has leaves the other half empty. Names that differ only in upper and
  lower case are shown as they are on each side
- What will be deleted has the colour for that, and what is newer is brighter, as now
- The rows are the same in both views. The chosen rows, the keys, the menus and the place in the
  list stay when the view changes
- Names have half of the room. Without enough of it, times go first, then sizes. A long path
  loses the beginning of its folders, but never the name

Tests
- The room for each column in wide and narrow windows
- End to end: changing the view with chosen rows, choosing what happens in both views, starting
  the program again, files on one side only, names that differ in upper case, 100 000 rows
- Pictures in both themes and languages, and in the smallest window

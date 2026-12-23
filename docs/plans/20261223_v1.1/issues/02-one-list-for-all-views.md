# 02. One list for all views

The list of files gets two more views: a brief one with names in columns, and one
with thumbnails. Scrolling, the cursor, marks and the mouse are the same in all
of them and must not be written three times.

- `Grid` knows where each item is, which ones are visible, and where keys lead
- The list does everything else that views have in common
- A view gives the size of its cells and draws what is in them
- The detailed view looks and works as before
- Long lists stay fast when everything is marked: the sum of the sizes is kept
  instead of being added up for every frame
- Marks do not survive the end of a connection, because the folder that is shown
  next can have files with the same names

Tests
- Keys, visible items and the length, for one column, columns and a grid
- 100 000 files scroll as fast as 1000, also when all are marked
- Cursor, wheel, marks and menus with the mouse

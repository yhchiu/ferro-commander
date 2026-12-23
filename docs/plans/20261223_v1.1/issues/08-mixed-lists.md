# 08. Lists of items from many folders

A tab shows the contents of one folder. Search results and the flat view need lists
whose items are in different folders, with everything that a list can do: sorting,
filtering, marking, all views, copying, renaming.

- A tab has a folder and a **source**: the folder itself, or places anywhere in the
  same file system. New files go to the folder, and so does what is copied there
- An item knows the folder it is in. What tells it from others is its path as seen
  from the folder of the tab, which is just the name for items of that folder.
  Marks, sizes and the cursor use that, so items with the same name stay apart
- The first row leads from such a list to its folder. The history remembers lists
  like folders
- The details have a column for the folder. The other views tell it when the mouse
  rests on an item
- What is in a chosen folder goes with it, and is not copied or deleted once more
- Renaming many files works across folders. What is in a folder is renamed before the
  folder, so that all paths stay right

Tests
- Sorting, filtering and marking items with the same name in different folders
- Reading again when items are gone, the history, following renamed items
- Renaming items of many folders, and back

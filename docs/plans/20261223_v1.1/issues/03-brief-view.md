# 03. Brief view

Shows only names, in as many columns as fit, so that far more files are in sight.

- Columns are filled from the top, more of them are to the right
- They are as wide as the longest name needs and fill the pane. One very long
  name must not leave a single column: names are cut then, and shown when the
  pointer rests on them
- Left and Right change the column, and the wheel scrolls sideways
- The titles above the list stay, because they sort it
- Every tab remembers its view, also after a restart. New tabs take over the view
  of the tab they are opened from
- Ctrl+F1 and Ctrl+F2 as in Double Commander, a menu next to the path, and the
  menu of the program
- While a filter is typed, Left and Right move in its text

Tests
- Width of the columns
- Keys, marks, wheel, sorting and the menu, in both panes
- Views of several tabs after a restart
- 100 000 files scroll as fast as 1000

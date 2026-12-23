# 13. Changing names in the list

F2 opens a field over the name instead of a dialog.

- Enter takes the name, Escape leaves it, a click elsewhere takes it if it is
  possible. The arrow keys and Tab take it and go on with the item above or below
- The next item is chosen before the list is sorted anew, so that going down a list
  meets every item once, however the names change
- Names are changed in the background, as this can take a while on servers. The
  field stays until that is done, and stays open with the reason if it failed
- The field belongs to the tab and knows its item by the key, not by the row

Tests
- Taking, leaving, impossible and taken names; going on in both directions; clicks
- All three views, and items of search results

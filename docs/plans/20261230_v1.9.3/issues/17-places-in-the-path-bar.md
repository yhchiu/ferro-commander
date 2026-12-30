# 17. Places in the path bar

The symbol of the computer at the beginning of the path leads to the top folder. All other
places need the sidebar, which can be hidden, and which only moves the active pane.

- The symbol has a small arrow at its lower right. A click on the arrow, or a right click on
  the whole symbol, opens a menu that looks like the one of tabs
- The menu has what the sidebar has, in the same order and with the same headings: places, the
  trash, favourites, drives and the network. Long menus scroll
- What the user chooses opens in the pane of that path bar, which becomes the active one. Drives
  that are not mounted, locked drives and servers behave as in the sidebar
- Servers have the same arrow at their name, and archives at the first part of their path. So
  the way back is always there
- A long path hides folders from the left, and today the symbol goes first. It stays, and the
  button for hidden folders comes after it
- A click on the symbol itself leads to the top folder, as now
- The sidebar and the menu get their items from one list, so that they cannot differ

Tests
- The items for all kinds of places: no favourites, no network, drives without a name, a server
  that is offline
- End to end: arrow and right click in both panes, the pane that is not active, a drive that
  has to be mounted, a hidden sidebar, a server, an archive, a very long path
- Pictures in both themes and languages, and in the smallest window

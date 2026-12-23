# 19. Tabs: locked, named, moved

- **Locked** tabs stay in their folder. Whatever leads to another folder opens a tab
  beside them: Enter, the folder above, a path, places at the side, search results.
  Lists of the same folder are fine, such as with all subfolders. They cannot be
  closed before they are unlocked. A lock is shown instead of the icon
- If the folder itself is gone, or its drive is unmounted or the server
  disconnected, the tab goes elsewhere as before and is not locked anymore. Its name
  goes too, since both were about that folder
- **Names** stay with the tab in every folder. Without one, a tab is called like its
  folder
- **Moving**: with the mouse, also to the other pane, or with Ctrl+Shift+PageUp and
  Ctrl+Shift+PageDown. A pane always keeps one tab
- All of it is in the menu of a tab and in the menu "Go", and there are commands for
  the toolbar and for keys
- `settings.json` keeps `names` and `locked` beside `folders` and `views`. Folders on
  the command line replace them. Tabs on servers are still not restored

Tests
- Leading out of a locked tab in several ways, closing it, unlocking it
- A locked tab whose folder is deleted
- Names, and the way back to the name of the folder
- Moving inside a pane, almost in place, to the other pane, the last tab, by keys
- A new start with and without folders on the command line

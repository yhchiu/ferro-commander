# 10. Tabs that wait

- At the start, only the tab that is shown in each pane is read. The others know their
  folder, name, view and lock, and are read when the user goes there
- A tab whose folder is missing stays, and shows the folder, the reason and "Try again".
  Enter and Ctrl+R do the same. Today it goes to a folder above, and the tab is lost. This
  is only about tabs that come back. If a folder disappears while it is shown, the tab still
  goes to the next one above
- Folders on the command line open in a tab of their own, which is shown. Tabs that were
  remembered stay behind it and wait. If one of them already has this folder, it is shown
  instead of a new one. Today, the folder replaces all tabs of the pane for good
- Waiting tabs are never read because of something else, such as files that change, hidden
  files, or a drive that is removed

Tests
- Forty tabs: two folders are read at the start, and each of the others once
- In the window: a missing folder that appears later, closing, moving, renaming and locking
  waiting tabs, a new start without having shown them, folders on the command line

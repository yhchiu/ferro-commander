# 09. Testing archives, and searching in them

- "Test archive" (Alt+Shift+F9) reads everything in the chosen archives, or in the one that
  is shown, and compares the checksums. Nothing is written
- If all is well, a message says how many files were read. Otherwise a list tells which
  files cannot be read, and why. It can be copied
- One damaged file does not end the test, and there is no question about it. A lost
  connection brings up a question as usual, because that is no damage
- An archive whose end is missing is damaged, even if the user chose before to see what is
  left of it
- The search has an option to look into archives, also into those in other archives
- Archives that need a password bring up no question during a search. Their names are
  searched, and their contents if the password was given before
- Enter, F3 and F4 work for files that were found in archives. "Show in pane" lists the
  archive in place of the files in it, because a pane shows one file system
- Errors in archives are described as damaged data, not as a copy that differs

Tests
- Damaged files, missing passwords, lost connections and stopping, with archives that fail
  on purpose
- A search with archives in archives, archives that contain themselves, and archives that
  cannot be opened
- The window: one and several archives, damaged and encrypted ones, the list, the search,
  and what can be done with its results

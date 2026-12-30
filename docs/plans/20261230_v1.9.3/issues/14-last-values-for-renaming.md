# 14. The last values for renaming many files

*Rename many* begins with the values that were used the last time: names, replacing, letters
and counter, also after a restart.

- They are kept when *Rename* is pressed. Closing the page without that keeps the older ones
- A line above the form says that these are the last values, and *Usual values* next to it
  empties the form. This is necessary because a part of the form is out of sight in small
  windows, and text to replace from the last time is easily overlooked
- Nothing is renamed before *Rename* or Enter, and the list shows the new names as always
- After renaming, the values stay in the form instead of going away. That needs the results of
  [13](13-results-of-renaming.md), or the same rule would be used for the new names at once
- The counter begins with the same number again
- Saved rules stay as they are

Tests
- Reading and writing the settings with and without last values, and with a rule that is not
  possible any more
- End to end: twice in a row, after a restart, after closing without renaming, the usual values,
  a saved rule in between, undoing

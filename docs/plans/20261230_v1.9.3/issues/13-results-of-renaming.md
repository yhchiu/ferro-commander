# 13. What renaming many files has done

After *Rename many*, the page shows the new names on both sides, an empty rule and "0 names
change". Nothing says that it worked. If it did not, the list shows the old name on both sides
and not the one that was wanted.

- The page stays and tells the result below the list: how many items have new names, with a
  green sign, and how many kept theirs, in red
- The list still has the old and the new name of each item, with a sign for success or the
  reason why not. Those that failed come first
- Enter closes the page now, and *Rename* has become *Close*. *Undo* stays where it is and tells
  its result the same way. *Try again* is there if something failed, and only takes those
- With the first change in the form, the page is as before, with the names that the files have
  now. So nobody renames twice by accident
- While it works, the page tells how many are done. It cannot be closed during that time. Until
  now, it could, and nobody learned what had failed
- If two items swap their names and the last step fails, one is left with a name in between.
  Until now, only the log had that name. The result has it as well

Tests
- Unit: counting while it works, in folders and in archives. Swapped names with a last step that
  fails
- End to end: all succeed, some fail, all fail, trying again, undoing with and without errors,
  Enter twice, a change in the form, closing while a slow server works
- Pictures in both themes and languages, with 1000 items, and in the smallest window

# 06. Cleaning up after a sudden end

If the program is killed or the computer stops, copies of archives, copies for other programs and
unfinished files next to their targets remain.

- The folder for temporary files of each running program has a file that is locked. At the start,
  folders whose lock is free are removed, in the background. That includes those of 1.9.3, by
  their names and their age of more than a day
- The program notes which unfinished files it has next to their targets on this computer, and
  crosses them out at the end. If some are left at the next start, a page lists them with their
  size, date and target. The user can delete them, all or some
- Copies of archives are only readable for the user. Today everybody on the computer can read
  them, also if the original is on a server with a password
- What is on servers is not looked for. The page only names those files

Tests
- Ending the program at different moments, then starting it: nothing is left, or it is on the page
- Two programs at the same time: none removes the files of the other
- Folders with similar names of other programs, links and files of other users are not touched
- Portable mode, and a folder that cannot be written to

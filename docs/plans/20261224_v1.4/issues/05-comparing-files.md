# 05. Comparing files

- Shows two files side by side: two marked ones, or the one under the cursor and the one in
  the other pane with the same name, or else the one under the cursor there. The page for
  synchronising folders opens it as well
- Texts are compared line by line, up to 32 MiB each. Lines that belong together stand next
  to each other, and in a changed line the changed words stand out
- The encoding of each file is found out on its own and can be chosen. Encodings and line
  ends make no difference, but the page says so if only they differ. Spaces and case can be
  ignored
- All other files are compared byte by byte at the same positions, whatever their size. This
  goes on in the background and ends after 10,000 differences
- The user goes from one difference to the next. Marks next to the scroll bar show where
  they are
- Another program can be used instead, for files on this computer
- The library `imara-diff` finds the differences. It is fast even if the texts have nothing
  in common

Tests
- Lines that were added, removed and changed, at both ends and in between; a missing line end
- Texts with 100,000 lines: nearly the same, nothing in common, and in another order
- UTF-8 and Big5, LF and CRLF
- Different bytes across the limits of blocks, files of different length, too many differences
- Which files are chosen, files that change or vanish, and other programs

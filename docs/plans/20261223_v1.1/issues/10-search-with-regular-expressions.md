# 10. Regular expressions and folders to leave out

- The name and the text can each be a regular expression. What is wrong with one is
  said while typing, and the search cannot be started
- `^` and `$` are the start and the end of a line, whatever the line ends are
- Files are decoded before a regular expression looks at them, with the encoding
  that the viewer would choose. A plain text is still looked for as the bytes that
  it has in several encodings
- Files are read in blocks. What a match at the end of a block means can depend on
  the next one, so it is looked at again together with that. Matches of more than
  64 KB may be missed
- Folders to leave out are given by their complete names, in which `*` and `?` are
  possible. They are not entered, and are no results either
- If hidden files are left out, hidden folders are not entered. Before, files in
  them were found

Tests
- UTF-8 with and without a mark, UTF-16 in both orders, Big5, and binary files
- Words before, on and after the border of two blocks; line starts and ends there
- Folders with similar names, hidden folders
- Mistakes in an expression

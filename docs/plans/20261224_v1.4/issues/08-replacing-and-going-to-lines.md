# 08. Replacing words and going to lines

Editor
- Ctrl+H or Ctrl+R adds a second field to the search bar. The words are replaced one after the
  other, or all at once. The first step only selects the next place
- Case can matter, and words can be a regular expression, in which `^` and `$` stand for the
  ends of a line. The replacement then knows `$1`, `\n` and `\t`
- Each step can be undone as a whole
- Ctrl+G goes to a line, or to a column in it with `120:5`
- The bar begins with the words that are selected, and what was found is marked while the bar
  has the keyboard

Viewer
- The search bar knows case and regular expressions too
- Bytes can be searched while they are shown. Hexadecimal numbers can have spaces between
  them. Words are found as UTF-8 and UTF-16, and other than English ones also as Big5, GBK
  and Shift JIS. The whole file is searched in the background, in both directions, from the
  position that is shown
- Ctrl+G goes to a line, or to a position among the bytes

Tests
- Finding words and bytes in both directions, across the ends of blocks, and in all encodings
- Replacements with groups, characters that cannot be typed and at the starts of lines
- Replacing one and all words in the window, undoing and redoing it, wrong expressions
- Going to lines, columns and positions, also beyond the end

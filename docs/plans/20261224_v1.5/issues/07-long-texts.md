# 07. Texts of any length

- The viewer kept texts in memory and showed only the first 32 MB of longer ones. Now it reads
  longer texts in blocks of 64 KB, only where the user is
- Places in such a text are bytes of the file. The bar at the side stands for bytes as well, so
  the end is reached at once. To find where a row begins, the program looks for the end of the
  line before it, at most 64 KB away. In longer lines it cuts where a character begins, which
  it knows for all encodings that the viewer offers
- Files of this computer are read once in the background to count their lines. Until then, the
  numbers appear only as far as it has come. Files on servers are only counted if the user
  wants to go to a line
- Words and expressions are looked for in the background, 1 MB at a time, which overlap by
  64 KB. An expression that matches more than that can be missed
- There are no colors, because they depend on everything before a place

Tests
- Rows, going back and forth, words where parts meet, in UTF-8, UTF-16, GB18030, Big5 and
  Shift JIS. Broken characters. Lines longer than what is looked at
- A file of 5 GB which is mostly empty (only on Linux)
- The viewer with a file of 35 MB: scrolling, the end, going to a line, looking for words

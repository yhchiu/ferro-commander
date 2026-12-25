# 05. Selecting text in the viewer

Today, egui selects in the labels that are on the screen. What is scrolled away is not
selected anymore, so "Select all" cannot work. The viewer gets a selection of its own: two
places in the text, no matter what is on the screen.

- Dragging selects, and scrolls at the edges. Double click for a word, three clicks for a
  line, Shift and a click to go on to there, Ctrl+A for everything, Ctrl+C to copy
- The menu has "Copy" and "Select all". The quick view works the same way
- Texts, long texts that are only read in parts, and bytes. In long texts, places are bytes
  of the file, like everything else there
- Bytes are selected on one of the two sides, and copied in the way of that side: as digits
  in the rows of the screen, or as characters
- The list keeps the keyboard while the quick view is open. After a click into the text,
  Ctrl+A and Ctrl+C are about the text until the next click elsewhere or another file
- At most 8 MB of text are copied. "Copy" is gray for more than that and says why, and
  Ctrl+C shows the same as a notice. "Select all" is gray for files that are larger
- What is not in memory is read in the background, from servers too. The clipboard changes
  only when everything is there
- Colors, marks of words that were found, and broken lines work as before

Tests
- Places and the text between them: one line, many, backwards, broken lines, tabs, wide
  letters, all encodings of long texts
- The limit: just below, just above, and a file of 5 GB which is mostly empty
- In the window: dragging beyond the edge, scrolling away and back, copying, the menu in the
  viewer and in the quick view, another file ends the selection
- By hand: 8 MB to another program on X11

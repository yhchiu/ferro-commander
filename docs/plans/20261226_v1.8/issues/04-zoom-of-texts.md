# 04. Zoom of texts in the viewer

- 75, 90, 100, 110, 125, 150, 175, 200, 250 and 300 %. Ctrl and the wheel, Ctrl and `+`, `-`,
  `0`, and a field in the bar of the viewer that shows the zoom. This is how pictures work
- For texts, long texts, bytes, Markdown and the quick view. While one of them has the
  keyboard, the keys no longer change the interface
- The zoom is kept for all files, also after a restart
- Rows get their height from the zoom and from the font. Today it is 18 points everywhere, and
  some fonts need more: Noto Sans Mono CJK has lines of 1.45 times its size
- The line at the top stays at the top, also with wrapped lines and in very long files. The
  selection stays
- One turn of the wheel is one step, so that no sizes in between are drawn

Tests
- Steps, their ends, and values from a file that are not in the list
- In the window: keys and wheel in each kind of view, the first line stays, the selection
  stays, the interface keeps its zoom, the zoom is back after a restart
- Rows of all steps do not overlap and cut nothing off, also with a font with high lines

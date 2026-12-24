# 08. Drawings (SVG)

- `svg` and `svgz` are pictures now, for the viewer and for thumbnails. The library is resvg,
  without its own reading of compressed files, which has no limit
- The viewer draws them as large as they are shown, in the background, up to 4096 pixels. Until
  a new size is ready, the old one is stretched. "Fit" makes small drawings larger
- Such a file is a program for drawing, and may come from anywhere:
  - Other files are never read, no matter how they are referred to. Pictures inside of the file
    are, up to 100 million pixels
  - The text can have 64 MB after it was unpacked, a million elements and 200 levels
  - Elements that use others are counted as often as they are used, before the library sees
    them. It follows patterns in patterns again and again, and hangs on a file of 20 KB
  - The memory for layers and the number of pixels to work on are estimated before drawing. If
    that is too much, there is an error instead of a picture
- Texts use the fonts of the computer, which are looked for only if there is a text
- What is transparent has squares behind it in the viewer and a light gray among thumbnails.
  Many drawings are black and could not be seen with the dark theme

Tests
- Sizes, compressed files, encodings, texts, that no other files are read
- Files that are made to take forever: copies of copies, patterns in patterns, markers, rules,
  layers, large tiles, slow filters, entities
- The viewer and thumbnails

Checked by hand with 6000 icons of Linux desktops: none is refused

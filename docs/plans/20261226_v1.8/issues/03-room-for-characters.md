# 03. Room for many different characters without OpenGL

- Glyphs are drawn once and kept in one picture. Without OpenGL, it has at most 2048 × 2048
  pixels, because the copy of the library in `third-party` sets no limit. If more is needed,
  all glyphs are drawn anew for every frame
- Set the limit to 4096 pixels. 8192 are not faster in practice, and took 700 MB in the
  worst case instead of 300 MB
- Pictures in the viewer use the same limit, but keep the old one without OpenGL. With 4096
  pixels, one of 24 megapixels takes 1.3 s of processor time instead of 0.7 s, and 425 MB
  of memory instead of 269 MB
- Nothing changes with OpenGL, where the graphics card gives the limit

Tests
- As many different characters as a page at 3840 × 2160 and 200 % can have take less than the
  80 % of the picture from which all are drawn anew, and with 2048 pixels they do not
- By hand: the time the real program needs for such a page while the mouse moves, before and
  after

# 03. Room for many different characters without OpenGL

- Glyphs are drawn once and kept in one picture. Without OpenGL, it has at most 2048 × 2048
  pixels, because the copy of the library in `third-party` sets no limit. If more is needed,
  all glyphs are drawn anew for every frame
- Set the limit to 4096 pixels. 8192 are not faster in practice, and took 700 MB in the
  worst case instead of 300 MB
- Check that pictures in the viewer still fit: they use the same limit
- Nothing changes with OpenGL, where the graphics card gives the limit

Tests
- A page full of different Chinese characters at 3840 × 2160 is laid out only once if nothing
  moves

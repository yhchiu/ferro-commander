# 12. Closing the window without losing anything

Found while v1.7 was checked, and part of version 1.7.1.

- Without OpenGL, the button that closes the window ended the program at once: changes in the
  editor were lost, and copying stopped. The library that draws the window there has to ask
  the program first, as the one for OpenGL does
- With OpenGL, the same happened to a window that is minimized or behind others, because the
  program does not draw it, and only looked for the wish to close while drawing. The window
  comes back to the front with the question

Tests
- In the window: with the button and with Ctrl+Q, a changed text, files that are being
  copied, a minimized window
- In both package tests: a changed text without OpenGL

# 09. The place of the window

- The program remembers where the window is, besides its size and whether it is maximized. A
  window that was maximized gets its former size and place when it is made smaller
- If the place is not on any screen, because one was unplugged or its resolution changed,
  the window comes to the nearest one, with its whole title bar on it, and is not larger
  than that screen
- A window that is minimized when the program ends comes back as it was before
- The settings get "Remember window and tabs", which is on. Without it, the program starts
  with the usual size and one tab in the home folder, and forgets what it knew
- With OpenGL and without it

Wayland does not tell programs where their windows are, and does not let them choose. There,
only the size and the maximized window come back.

Tests
- Places for one screen, two, one that is gone, smaller ones, other scales, screens left of
  the main one
- In the window: turning it off and on, files of older versions
- By hand: X11 with two screens and one that disappears, Wine

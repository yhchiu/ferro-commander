# 06. Dragging files to other programs on Linux

- As on Windows, the system takes over when the pointer leaves the window with files of this
  computer. The window does not stand still here
- X11: the program speaks the protocol XDND itself, on a connection of its own. The library
  for windows still hears of the pointer and the button, so the way back into the window is
  nothing special. The pointer shows whether the other program takes the files. Escape ends it
- Wayland: only the program that owns the window can start dragging, and has to name the press
  of the button that has begun it. The library for windows does not tell it, so the program
  asks for mouse events of its own on the same connection. The desktop then no longer tells
  where the pointer is, except that it is above this window again
- For the same reason, files from other programs can now be dropped on the window on Wayland,
  which the library for windows cannot do either
- Others are told that files can be copied or moved. With Shift, file managers move them. This
  program never deletes anything afterwards
- With the software renderer on Wayland, files cannot be dragged out: that library does not
  tell what the window is. The program uses it only where OpenGL does not work

Tests
- Lists of files: all names, and what other programs write
- `scripts/drag-tests.sh x11` and `wayland`: to a program made with GTK, out of the window and
  back, from the other program, and closing the window, on X11 (Xvfb) and on Wayland (sway)

Not tested: the desktops GNOME and KDE on Wayland

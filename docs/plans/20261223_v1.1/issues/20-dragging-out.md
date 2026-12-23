# 20. Dragging files to other programs on Windows

Files of this computer can be dragged out of the window, to the Explorer or to any
other program that takes files.

- As long as the pointer is inside, dragging is what it was. Outside, the system
  takes over (`DoDragDrop`) and calls back only when the button is released. The
  window stands still for that time
- If the files come back to this window, that is told to the interface as if the
  button had been released there. So they land on the same folders, side places and
  tabs as without the detour, and not as files from a stranger
- Others are told the names (`CF_HDROP`) and that copying is preferred, as inside of
  this program. With Shift, the Explorer moves them. This program never deletes
  anything afterwards, whatever the other one says it did
- Others may copy after dragging ended (`IDataObjectAsyncCapability`), so that the
  window does not stand still until they are done
- Files on servers cannot be dragged out: others need them on this computer
- Linux needs different ways for X11 and Wayland, which the library for windows does
  not have. That is not part of this version

The objects that others call are made with the crate `windows`, which the library for
accessibility already brings along. Everything else still uses `windows-sys`.

Tests
- The names of files in the form that others read, on every system
- The objects through their real interfaces, on Windows
- Leaving the window, coming back, on every system with a stand-in for the others
- `scripts/test-windows.sh` drags a file from one window of the program to another

Not tested yet: the Explorer of real Windows 7 and 11

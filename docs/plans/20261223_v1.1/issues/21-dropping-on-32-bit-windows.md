# 21. Dropping files on the 32-bit program

Dragging a file between two windows of the 32-bit Windows package did nothing. The
same is true for files from the Explorer, and since the first version.

The cause is in winit 0.30: it declares the place where something is dropped as an
address, but Windows passes the place itself. Both take one register on 64-bit
systems. On 32-bit ones the place takes twice the room of an address, so that winit
writes its answer to an address that is a coordinate. The newest release, 0.30.13,
still does that.

- On 32-bit Windows, the window gets a target of our own instead of that of winit.
  It hands the names of the files to the interface, where they are treated like
  those from winit
- 64-bit Windows is left as it is
- This can be removed when winit is corrected

Tests
- The target through its real interface, on Windows
- What the interface does with the files, on every system
- `scripts/test-windows.sh` with the i686 package, which found this

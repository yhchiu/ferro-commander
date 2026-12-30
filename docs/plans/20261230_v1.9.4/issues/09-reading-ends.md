# 09. Reading only what somebody looks at

The viewer reads the last page of a text as soon as it is opened, to know how far it can scroll.
In a packed file that means unpacking everything. What it has begun to read, it reads to the end,
even if it was closed long ago.

- If a file cannot be read from any place at once, the last page is only looked up when the user
  goes there. Until then the scroll bar goes by the size
- Closing the viewer, changing the file or jumping somewhere else ends reading within half a
  second, also in archives and on servers. The same is true for quick view, hints and thumbnails
- While somebody waits for a place far back in a packed file, the viewer says how far it is

Tests
- Viewing a packed file in a zip on a server: only a few MiB over the network, and no temporary
  file for a tar.gz
- Closing, changing and jumping while it loads, with a server that counts what is read
- Going to the end, back and forth. The scroll bar with short and long last lines

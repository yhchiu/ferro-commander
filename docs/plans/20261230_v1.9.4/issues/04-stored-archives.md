# 04. Archives that are only stored in others

An archive in another one is copied before it is opened. If the outer one does not pack it, it
can be read right there, as if it were a file of its own.

- True for what a zip only stores and for what is in a tar without compression, also over several
  levels. Other programs still need a copy
- The file system of an archive tells whether a file can be read from any place without going
  through what comes before it. Ticket 09 needs the same

Tests
- A zip stored in a zip and in a tar, on this computer and on a server: no temporary file, and
  only a few MiB over the network
- Packed ones are still copied. The same contents in both cases
- Encrypted ones, and an inner archive that is damaged

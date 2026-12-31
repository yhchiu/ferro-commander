# 01. Places in the middle of zip files

While a file is unpacked, the plugin remembers the state of the unpacker every 16 MiB. Reading
from a place then begins at the nearest one before it.

- At most 512 places for each file, which is 22 MiB. For larger files they are further apart
- They stay as long as the archive is open, for the four files that were read last
- Whoever reads from the middle first makes them on the way
- Reading from the beginning, as for extracting, keeps the faster library and makes none. Only
  files over 16 MiB get places
- Encrypted files too, if their encryption can begin in the middle. That is so for AES, but not
  for the old one of zip
- A step without a place so far goes on from the last known one instead of the beginning

Tests
- Random places in random files with all levels of packing: the same as unpacking everything
- Files with stored and packed blocks, very small and empty ones, damaged ones
- How much is read from a server for the end, the page before it, and the middle
- The memory with 512 places

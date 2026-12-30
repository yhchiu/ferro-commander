# 02. Places in the middle of tar.gz files

The same for tar.gz and for single gz files. They no longer need a temporary file to go back.

- Opening a tar.gz reads all of it for the names. The places are made on that way, so viewing is
  quick from the first file on
- Several gz files in one, as some programs make them, work as well
- tar.xz, tar.zst, tar.bz2 and 7z still keep what they have unpacked, as in v1.9.4

Tests
- Each file of an archive at random places, compared with extracting it
- The end of a log of 5 GiB: no temporary files, less than 80 MiB of memory
- Archives whose end is missing, and ones with several gz files

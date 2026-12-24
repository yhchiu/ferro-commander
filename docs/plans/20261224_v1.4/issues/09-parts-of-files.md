# 09. Cutting files into parts

- Tools → Split cuts files into parts with a chosen size, such as `film.mkv.001`. There are
  usual sizes, for example for FAT32, and any other one can be typed. The dialog tells how
  many parts there will be, and refuses more than 9999
- A small file `film.mkv.crc` keeps the name, the size and the CRC-32 of the original. It is
  like that of Total Commander and Double Commander, so that they can read it, and the other
  way round
- Tools → Combine parts puts files together from any of their parts. The rest is found in the
  same folder. Counting can start with zero. Missing parts, a wrong size and a wrong checksum
  are noticed before anything is replaced
- One question is enough if there are old parts with the same names. Another name can be
  chosen for all of them
- If something goes wrong or the job is cancelled, no parts are left, because they are of no
  use. A damaged part can be written again without the ones before
- Both work with servers and archives

Tests
- Files of several sizes come back the same, including empty ones and exact multiples
- The notes are those of other programs, also in Big5, and never lead to other folders
- Damaged, missing and leftover parts, old files, refused writing, archives
- The dialogs, from cutting to combining

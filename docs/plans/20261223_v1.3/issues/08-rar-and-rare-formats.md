# 08. RAR and rare formats

- RAR archives open like others: old and new versions of the format, archives that are one
  piece, encrypted, divided into several files, or part of a program that unpacks itself
- So do arj, cab, cpio, deb, iso, lzh, rpm, squashfs, wim, xar, disc images and others that
  7-Zip knows, and zip archives that are divided with `.z01`
- Any part of a divided archive leads to the whole of it. "Extract" takes several chosen
  parts for one archive
- These formats can only be read. unrar or 7-Zip does it, as a program of its own: the
  license of the code for RAR does not allow it to be a part of this program
- The package for Windows has 7-Zip in it. On Linux, the program of the system is used. If
  there is none, a question shows the command that installs it, and the archive opens as
  soon as that is done
- 7-Zip of Debian and others comes without RAR. The program finds out and asks for unrar
- `FERRO_7ZIP` and `FERRO_UNRAR` name other programs
- Files are read while they are unpacked, without writing them to the disk first. Passwords
  never appear in the list of processes
- A damaged file fails, and the others can still be read

Tests
- Samples of both RAR formats, made with rar 5.40 and 7.00: plain, as one piece, with a
  password, with hidden names, in parts, with links, and with names that have a meaning for
  a shell or for the programs
- The same tests with unrar 5.61 and 7.00, and 7-Zip 16.02 (of Debian 10), 23.01 and 26.06
- A question if no program is there, and a program that appears while it is shown
- Windows programs in Wine
- The window: parts, passwords, archives in archives, extracting

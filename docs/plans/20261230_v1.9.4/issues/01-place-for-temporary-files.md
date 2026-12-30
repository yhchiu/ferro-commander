# 01. One place for temporary files

Six parts of the program write temporary files. They get one common way to do it:

1. What was unpacked from a tar.gz, 7z, rar or iso
2. Copies of archives for 7-Zip and unrar
3. Copies of archives that are in other archives
4. Files whose size is not known, while a tar is made
5. 7z archives for a server, and what goes into a zip on a server
6. Copies of files that open with other programs

What they have in common:

- The folder: the one from the settings, or else `TMPDIR`, or else the one of the system. If that
  one is in memory, as on Debian 13, it is `/var/tmp`. If there is nothing but memory, at most a
  quarter of what is free is used
- Before writing, and again after each 64 MiB, it is checked that enough stays free: a tenth of
  the disk, but not more than 2 GB. A limit can be set as well. It counts for all temporary files
  together
- Files have no name wherever possible. The others are in one folder for each running program,
  which only the user can open
- Plugins ask the program for the folder and for room. The table for plugins gets a member at its
  end. A plugin in an older program does what it does now
- Programs that are started for a plugin, such as rclone, 7-Zip and unrar, use the same folder.
  Programs that the user starts do not
- The settings show the folder, how much is in it, how much is free, and both limits
- The reasons become ADR 0011, and the new member is added to ADR 0003

Tests
- Which folder is chosen: settings, `TMPDIR`, a disk, memory, a folder that is gone or cannot be
  written to
- Limits on small and large disks, several files at the same time, room that is given back
- Permissions of the folder. Old plugins with a new program, and the other way round
- With a small file system in memory: each of the six uses ends before the disk is full

# 0011. The program decides about the room for temporary files

Status: accepted

## Context

The program and its plugins write temporary files that can be as large as what the user opens:
what comes out of an archive that can only be unpacked from the beginning, copies of archives
for 7-Zip and unrar, archives that are in other archives, and files that other programs open.
Up to version 1.9.3, each of the six places that do so asked the system for a folder and wrote
until it was done. An archive of 5 GB on a server filled the disk, or on Debian 13, which keeps
`/tmp` in memory, the memory.

A limit has to count for all of them together. Plugins are libraries of their own, so they have
no common variables with the program or with each other.

Options considered:

- **A fixed limit for each place.** 1 GB is more than some small disks have, and a user with
  500 GB free does not see why an archive of 2 GB cannot be opened. Six places with a limit each
  still take six times as much
- **Only a limit that the user sets.** Most people never see the setting, and find out when the
  disk is full
- **Writing until the disk is full.** Other programs fail then, and some lose data

## Decision

The crate `ferro-temporary` is the only one that makes temporary files. Whoever writes one asks a
`Room` first. The program has the `Store`, which decides, and plugins get one that passes every
question on to the program. For that, the table that plugins get from the program has new members
at its end, see [ADR 0003](0003-plugin-abi.md).

- **What stays free matters, not what is used.** A tenth of the disk always stays free, but not
  more than 2 GB. If the folder is in memory, all temporary files together get a quarter of
  what is free there
- **The user can set a limit** in the settings, for all of them together. There is none at first
- **Asked before writing, in steps.** The first step is 1 MB, and each one is as large as
  everything before, up to 64 MB. Whoever knows the size asks for all of it first. Others also
  write to the disk, so there can be too little room nevertheless
- **The folder** is the one from the settings, then `TMPDIR`, then `/tmp` or `/var/tmp`,
  whichever is on a disk. On Windows it is the one of the system. If a folder does not work,
  the next one is used, and the settings say so
- **The user agrees to copies of whole archives**, from 100 MB on. Such a copy is the largest
  temporary file, and the only one that is made before there is anything to see. The program
  makes the copies of archives in other archives and knows their size. It needs none if the other
  archive has the file as it is, which `Entry::stored` tells. Plugins that copy an
  archive for another program say so with `User::may_copy`. Whatever the user did not ask for,
  such as a hint or a tab of the last time, does without
- **What only saves time goes first.** An archive that can only be unpacked from the beginning
  keeps what somebody may need again. If there is no room for something else, the program removes
  what nobody has used for ten seconds, beginning with the oldest, in the plugins as well
- **An archive is only open while somebody needs it**: a tab or a page that shows it, or whoever
  reads or changes it. After a minute it is closed, and its copies are gone. The object stays with
  whoever has been there, such as the history, and opens the archive again with what is known
  about it. A job that deletes, moves or replaces an archive closes it before, because some
  systems and Samba refuse that for open files, and for the folders that they are in
- **Without room it takes longer.** Nobody gets an error because of a file that only saves time.
  The program notices that a plugin asked in vain and went on, and says why below the list or in
  the viewer
- **Archives that go to a server** are written there directly, except where nobody can go back or
  the service wants to know the size first. Then they are temporary files until they are complete,
  which `Caps::DRAFTS` tells, and a job looks for room here as well as there. Otherwise rclone
  would keep them in the same folder, without anybody asking
- **Files have no name** wherever that is possible, so they are gone if the program is killed.
  The others are in one folder for each running program, which only the user can open. That
  folder has a file that is locked as long as the program runs. At its start, a program removes
  the folders of others whose lock is free. Folders of 1.9.3 have no such file, so they go when
  nobody has written to them for a day
- **Files next to their targets are not temporary.** They get their real name once they are
  complete, and may be all that is left of something. So every running program has a list of
  them in its settings folder, locked in the same way. The file systems keep it, because all of
  them, also those in plugins, tell in `WriteOptions::part_of` what a file is going to be. The
  next program that starts asks the user what to do with those that are left, and only names
  those that are on servers
- **Programs that work for a plugin**, such as rclone and 7-Zip, are told to use the same folder.
  What they write there does not count, because nobody knows about it. Programs that the user
  starts have nothing to do with it

## Consequences

- Plugins that are older than 1.9.4, or are not written in Rust, still write wherever they want.
  A new plugin in an older program does what it did before
- Every temporary file needs `ferro-temporary` instead of `tempfile`. What is small and has a
  fixed size, such as a list of names for 7-Zip, only uses the folder
- The settings can tell how much is in use

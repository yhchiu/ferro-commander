# Ferro Commander v1.9.4: large files do not fill this computer

Whatever the size of a file, the program does not fill the memory or the disk of this computer
without asking. What it writes for itself has a place and a limit that the user can see and
change, and goes away again. If there is no room, the program says where and how much is missing.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## What there is, and what is missing

As of 1.9.3. All of this was measured with files of 5 GiB, unless another size is given.

| Problem | Today | Ticket |
|---------|-------|--------|
| Six parts of the program write temporary files, each on its own | No limit, and nobody looks whether there is room. Debian 13 keeps `/tmp` in memory, so there they fill the memory | [01](issues/01-place-for-temporary-files.md) |
| Opening a rar or iso on a server, or an archive in another one, copies all of it first | 5120 MiB for an iso, without a question or its progress | [02](issues/02-ask-before-copying-archives.md) |
| What is unpacked from tar.gz, 7z, rar and iso is kept, to be able to go back | 5120 MiB, for a tar.gz as soon as it is viewed. If the disk is full, each step takes 7 to 8 seconds and nobody says why | [03](issues/03-unpacked-contents.md) |
| Archives that are only stored in another one are copied too | 5120 MiB, although they could be read where they are | [04](issues/04-stored-archives.md) |
| Leaving an archive does not close it | Three rar archives, one after the other: 423, 846, 1269 MiB | [05](issues/05-close-archives.md) |
| Files stay behind if the program is killed | 1.3 to 2.7 GiB, and others can read the copy of an archive. Nothing removes them later | [06](issues/06-clean-up.md) |
| "The disk is full" | It does not say which one. Archives are made and changed without looking for room first | [07](issues/07-full-disks.md) |
| Changing texts | 3778 MiB for a text of 8 MB, 3.6 seconds to open it and 0.6 for each picture | [08](issues/08-editor.md) |
| Viewing a file in a zip | F3 alone fetches 1696 MiB, because the last page is read as well. Closing the viewer does not end it | [09](issues/09-reading-ends.md) |
| No memory left | The program is gone, without a word and without a report | [10](issues/10-out-of-memory.md) |

Tickets 02, 03, 06 and 07 need 01, and 04 is easier after 02. The others can be done in any
order.

What only takes long or moves much data is in [v1.9.5](../20261230_v1.9.5/spec.md).

## What is fine already

These need a fixed amount of memory, no matter how large the files are, and write no temporary
files. The numbers are for the whole program, of which the window needs about 28 MiB.

- Copying 5 GiB to and from this computer, SMB, FTP, SFTP, NFS, WebDAV, S3 and rclone: 10 to
  63 MiB. Sending to S3 and rclone was only measured up to 4.9 and 3.2 GiB, because the disk for
  the tests was full
- Viewing texts and bytes, going to the end and back, and searching: 44 to 61 MiB. That includes
  the end of a log of 5 GiB, packed in a zip of 22 GB on a server: 49 MiB
- Extracting and testing archives, checksums, duplicates, synchronising and searching in files:
  9 to 43 MiB
- Copying, extracting and opening with other programs look for room first, and ask

## Decisions

- **Room that must stay, instead of a fixed limit.** Temporary files leave a tenth of the disk
  free, but not more than 2 GB of it. A fixed limit is too much for a small disk, and too little
  for a large one. Who wants one can set it
- **`/tmp` only if it is on a disk.** If it is in memory, `/var/tmp` takes its place, which is
  meant for larger files. A folder from the settings or from `TMPDIR` comes first
- **The program manages the room, and plugins ask for it.** Otherwise two plugins could each
  think that the rest is theirs. The interface of plugins gets a new member at its end, as
  before, so older plugins still work
- **Files without a name wherever possible.** The system removes them even if the program is
  killed. Only programs such as 7-Zip need a name
- **Ask before a whole archive is copied, but not for small ones.** A question for each rar of
  10 MB would be in the way. The question begins at 100 MB, which can be changed
- **Leaving an archive closes it.** Going back opens it again, which takes a while for a large
  tar.gz. Otherwise nobody knows why the disk is full. Passwords are remembered until the program
  ends, as now
- **The editor still ends at 8 MB.** The trial says that more would work now. That can be decided
  after it has been in use
- **Nothing is deleted that could be of use.** Leftovers of the program itself go away. Files
  that were being written next to their target are only listed, and the user decides

## Trials

- **Editor.** One that lays out only the lines on the screen needs 66 MiB for the text of 8 MB
  instead of 3778. A picture takes 12 ms instead of 585, and typing 60 ms. All rows are where they
  were before. The text field of egui takes this without a change, because the program may give it
  the layout. It also showed another problem: for undoing, egui keeps the whole text after each
  pause, up to 100 times. 20 pauses took 184 MiB
- **No memory left.** A small layer around the allocator can write a line into a file that is
  already open. That works, and costs nothing that can be measured. It also sees requests whose
  failure is expected, so a line alone does not mean that the program ended because of it
- **Full disks.** With 1 GiB of room, copying and extracting ask before they begin. An iso on a
  server and an archive in another one stop with an error after 1 GiB, and clean up. The message
  is the name of the archive with "The disk is full", as if the server were
- **Stopping.** Copies of archives stop within 0.2 seconds and are removed. A tar.gz that is
  being opened takes up to 5 seconds
- **Killed.** Copies for 7-Zip and unrar stay, and so do unfinished files next to their targets.
  Archives in other ones, and 7z archives for a server, leave nothing

Not tried, only read in the source: Windows, and programs with 32 bits. With a limit of 2 GB of
memory, the editor ends the program for the text of 8 MB, so that is to be expected with 32 bits.

## Result

The same measurements as before the plan, with version 1.9.4.

| What | Before | Now |
|------|--------|-----|
| F3 on a text of 5 GiB in a zip on a server | 1696 MiB fetched | 1 MiB |
| The same in a tar.gz on this computer | 5120 MiB of temporary files | None |
| Opening an iso of 5 GiB on a server | 5120 MiB copied without a question | A question first. Without enough room, a message at once |
| Opening an archive that another one only stores | 5120 MiB of temporary files | None |
| Three rar archives on a server, one after the other | 1269 MiB stay until the tab closes | All gone a minute after leaving them |
| Changing a text of 8 MB | 3778 MiB of memory | 60 MiB, and 200 MiB for the whole Windows version with 32 bits |
| The end of a tar.gz with 1 GiB of room | The disk is full while it reads | Reads on without a temporary file |
| Killed while it copies an archive | Up to 2.7 GiB stay for ever | Removed at the next start, or listed |
| No memory left | Not a word | A message at the next start |

The Windows versions were only run in Wine, and on a real Windows by the automatic tests.
What needs other computers is on the list of tests that are done once at the end.

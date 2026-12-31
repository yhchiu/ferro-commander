# Ferro Commander v1.9.5: large files without waiting

What still takes long or moves much data after [v1.9.4](../20261230_v1.9.4/spec.md): going to
places in packed files, comparing texts, large pictures, and changing archives on servers.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## What there is, and what is missing

As of 1.9.3, measured like the numbers of v1.9.4.

| Problem | Today | Ticket |
|---------|-------|--------|
| Every step in a packed file of a zip begins at its start | The end of a log of 5 GiB on a server: 21 to 23 seconds and 1737 MiB. Each further page back costs up to 847 MiB again | [01](issues/01-places-in-zip-files.md) |
| Going back in a tar.gz needs a copy of all its contents | 5120 MiB of temporary files for 885 MB | [02](issues/02-places-in-tar-gz.md) |
| Comparing texts with millions of short lines that repeat in another order | 934 MiB for twice 32 MB, not done after 80 seconds, and nothing can stop it | [03](issues/03-comparing-texts.md) |
| Large pictures and thumbnails | 1074 MiB for 16000 × 16000 points, 768 MiB for eight thumbnails of 9800 × 9800. Both are the same with 32 bits | [04](issues/04-pictures.md) |
| Texts with very many lines | 912 MiB for 32 MB of empty lines, but 105 MiB for a usual log | [05](issues/05-rows-of-texts.md) |
| Searching through archives in archives | 25.7 GB fetched and 5120 MiB of temporary files for a folder with two of them | [06](issues/06-searching-in-archives.md) |
| Changing a zip on a server | Deleting a file of 11 bytes from a zip of 5 GB moves 10.3 GB. Nothing says so before | [07](issues/07-changing-archives-on-servers.md) |
| Opening the same file again with another program | Another copy each time: three times 32 MB are 96 MiB | [08](issues/08-one-copy-for-programs.md) |

Ticket 02 needs 01, and 06 needs 02 to 04 of v1.9.4. The others can be done in any order.

## Decisions

- **Remember places instead of contents.** The state of the unpacker every few MiB is enough to
  go on from there. The first way to the end of a file still leads through all of it. After that,
  each step is short
- **Only for the packing of zip and gzip.** Other methods have a state of up to 64 MiB, or more,
  for each place. They stay with temporary files
- **Texts are compared in parts.** Differences that move very far are then shown as removed and
  added, which is what most people expect for such texts anyway
- **Changing an archive on a server still writes a new one.** Changing it in place would lose the
  archive if the connection breaks. It only says how much it will move

## Trials

- **Places in a zip.** The log of 5 GiB has 319 places, one for each 16 MiB, with 43 KiB each. That
  is 13 MiB of memory. The first way through takes 10.3 seconds instead of 7.3, because another
  library has to unpack it. After that, a step to the end, the middle or a third takes 0 to 44 ms
  and reads 0.1 to 2.7 MiB, instead of 847
- **Comparing.** Of the same two texts, the first 200 000 lines take 45 ms with the method of
  today, and 1.2 seconds with the other one of the library. All 6.9 million lines are not done
  after 45 seconds with either of them. So the time grows much faster than the texts, and parts help

## Result

The same measurements as before the plan, with version 1.9.5.

| What | Before | Now |
|------|--------|-----|
| The end of a log of 5 GiB in a zip on a server | 21 to 23 seconds, 1737 MiB fetched | 12 seconds, 854 MiB fetched |
| From there pages back, to the start and to the end again | Up to 847 MiB for each step | At once, with a few MiB at most for all of them |
| Going back in a tar.gz of 885 MB | 5120 MiB of temporary files | None, and 56 MiB of memory |
| Comparing two texts of 32 MB that have little in common | 934 MiB, not done after 80 seconds | 586 MiB, done after 1.6 seconds |
| A picture of 16000 × 16000 points | 1074 MiB | 78 MiB |
| Eight thumbnails of pictures of 9800 × 9800 | 768 MiB | 31 MiB |
| 32 MB of empty lines | 912 MiB | 57 MiB |
| Searching through archives in archives | 25.7 GB fetched, 5120 MiB of temporary files | 10.3 GB, none |
| Deleting a small file from a zip of 5 GB on a server | 10.3 GB without a word | 10.3 GB after a question that says so. Nothing after "Cancel" |
| Opening a file of 32 MB with another program three times | 96 MiB of temporary files | 32 MiB, gone when the program ends |

The memory is that of the whole program. All of it was measured on Linux. The Windows versions
were only run in Wine, and on a real Windows by the automatic tests. What needs other computers
is on the list of tests that are done once at the end.

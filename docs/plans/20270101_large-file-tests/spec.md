# Tests and measurements with large files

Before [v1.9.4](../20261230_v1.9.4/spec.md) and [v1.9.5](../20261230_v1.9.5/spec.md), somebody
measured what the program needs for files of 5 GB, with programs that were not kept. Every
problem that was found there has a test now. What was fine has none: if copying to one of the
servers started to need more memory tomorrow, nobody would know.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task. Nothing here
changes the program, so there is no new version for it.

## What there is, and what is missing

As of 1.9.5.

| What | Today | Ticket |
|------|-------|--------|
| The memory for copying, checksums, searching, synchronising, splitting and archives | Only measured by hand, no limit in any test | [01](issues/01-limits-on-this-computer.md) |
| The memory for comparing texts that have little in common | Tests look at the result, not at the memory | [01](issues/01-limits-on-this-computer.md) |
| The same for the servers and for rclone, and how much goes through the network | Only measured by hand | [02](issues/02-limits-on-servers.md) |
| The measurements with 5 GB | Only the numbers are in the plans | [03](issues/03-measuring-again.md) |

Folders with very many files are left out, because their lists are still to become
[smaller](../20261229_v2.0/issues/10-smaller-lists.md). That ticket adds its own tests.

## Decisions

- **The same tests for small and for large files.** What a task may need does not depend on the
  size of the file, so the limits are the same for both. With 256 MiB the tests run on each
  push. With 5 GiB somebody starts them by hand, before a release for example
- **One program for each task.** Only so the memory of one task can be told from that of
  another, and a task that ends the whole program is one failure among others
- **What the system says counts.** The most memory that the program had, the programs that it
  started, the room that files take in the folder for temporary files even if they have no name
  anymore, and the bytes that went through the network
- **No workflow for the large files.** They need 22 GB of room and many minutes
- **7z archives are made with the fast level.** The usual one takes more than twenty times as
  long here. It needs 12 times 8 MB for each processor, but not more than 1.5 GiB for all of
  them, whatever the size of the file is. With four processors that was 509 MiB

## Result

Of 1.9.5 with files of 5 GiB, in a container with four processors, everything on one disk.
Everything is within the limits, and not more than with 256 MiB, except that the program of the
tests is not optimised and mostly needs 5 to 20 MiB more.

| On this computer | Memory | Temporary files | Time |
|------------------|--------|-----------------|------|
| Splitting a file and putting it together | 8 MiB | none | 19 s |
| Copying and comparing with the original | 8 MiB | none | 8.2 s |
| Checksums | 8 MiB | none | 4.8 s |
| Searching in files | 8 MiB | none | 1.5 s |
| Finding duplicates | 8 MiB | none | 4.6 s |
| Synchronising by contents | 7 MiB | none | 1.4 s |
| Comparing bytes | 9 MiB | none | 1.7 s |
| Looking at a text | 35 MiB | none | 2.5 s |
| zip: making it | 29 MiB | none | 26 s |
| zip: testing it | 16 MiB | none | 8.1 s |
| zip: extracting it | 16 MiB | none | 12 s |
| zip: looking at a text in it | 50 MiB | none | 23 s |
| tar.gz: making it | 29 MiB | none | 26 s |
| tar.gz: testing it | 46 MiB | none | 19 s |
| tar.gz: extracting it | 46 MiB | none | 23 s |
| tar.gz: looking at a text in it | 52 MiB | none | 9.1 s |
| 7z: making it | 98 MiB | none | 59 s |
| 7z: testing it | 17 MiB | none | 53 s |
| 7z: extracting it | 17 MiB | none | 52 s |
| 7z: looking at a text in it | 40 MiB | 5120 MiB | 108 s |
| Looking at 32 MB of empty lines | 63 MiB | none | less than 0.1 s |
| Comparing two different texts of 32 MB | 236 MiB | none | 1.2 s |

| Server | Memory, there and back | Network, there and back | Time, there and back |
|--------|------------------------|-------------------------|----------------------|
| SMB | 17 and 29 MiB | 5132 and 5130 MiB | 10 s and 10 s |
| FTP | 13 and 13 MiB | 5140 and 5125 MiB | 4.6 s and 8.5 s |
| SFTP | 18 and 39 MiB | 5156 and 5146 MiB | 11 s and 12 s |
| NFS | 32 and 24 MiB | 5129 and 5131 MiB | 8.0 s and 7.7 s |
| WebDAV | 21 and 15 MiB | 5127 and 5130 MiB | 7.0 s and 12 s |
| S3 | 62 and 15 MiB | 5130 and 5127 MiB | 12 s and 8.6 s |
| rclone | 8 and 11 MiB | 5205 and 5130 MiB | 3.9 s and 2.6 s |

rclone itself needs another 61 MiB. Nothing of this takes room for temporary files.

A zip of 2.1 GiB with the same file, on the SMB server: extracting it takes 40 MiB of memory,
reads 2172 MiB and is done after 12 s. Going to the end of the text in it, back, and searching all
of it takes 72 MiB, reads 4339 MiB, which is the archive twice, and is done after 24 s.

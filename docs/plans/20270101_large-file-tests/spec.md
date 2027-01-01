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

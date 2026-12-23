# 11. Going on with interrupted copies

There are two cases.

**A file is there already**, perhaps from another program, and is shorter than the
original. The question about it offers "Resume".

- It is not offered if the original is newer than the file (two seconds are
  allowed), because then it has changed since
- The last 4 MB of the file are compared with the original. If they differ, the
  question comes again without this answer
- When moving, all of it is compared, because the original is deleted afterwards
- The file is written to where it is, and stays as it is if something goes wrong
- For all conflicts it means: complete what is incomplete, leave what has the same
  size and is not older, ask about the rest

**A copy of our own fails**, for example because a connection broke. What was
written so far stays while the question about the error waits.

- "Try again" goes on where it stopped, if the original has the same size and time
  as before. Otherwise it starts over
- The last 4 MB are compared here too. The SMB plugin has up to 4 MB on their way at
  once, so that there can be holes in the end of the file
- The size is checked at the end: a server that has not noticed the end of the first
  connection can still write what came over it
- Skipping or stopping removes what was written
- The question tells how much is there already

Tests
- Contents after going on from several lengths, and how much was read and written
- An original that changed, a file that is something else, one with a hole
- A connection that breaks in both directions, with and without an old file
- The same with vsftpd, an FTP server with machine listings, and Samba, behind a
  relay that breaks all connections after 20 MB

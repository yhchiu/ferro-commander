# 07. Changing archives on servers

A zip on a server is fetched, changed and written again as a whole.

- Before that, the program says how much it moves: "The archive has 5.0 GB. Changing it moves
  10 GB in all". It asks from the same limit on as for copies of archives
- Files that were dropped one after the other within a few seconds are added in one go
- What was in the archive already is copied on the server if it can do that: SMB and NFS 4.2
  cannot be relied on for it, so this is only looked into and written down here

Done:
- The question comes before anything is fetched, once for each job and each change. An archive
  in another one is about the outermost file, since that is what gets written. Files of this
  computer never ask
- A job that adds files to an archive of 16 MB or more on a server waits 3 seconds for more of
  them. Everything that is copied or moved into the same folder of the archive with the same
  options goes along. If another job changes the archive already, it waits for its end too

What servers can copy themselves. When files are added to a zip, everything before its list of
files stays the same, so a server that copies a range of one file into another one would only
need what is new:

| | A range of a file | |
|---|---|---|
| SMB | Yes, `FSCTL_SRV_COPYCHUNK` | Windows, and Samba since 4.1 without being set up for it. How much goes into one request is up to the server |
| SFTP | Yes, the extension `copy-data` | OpenSSH since 9.0 (2022). Debian 10 and 11 have older ones |
| S3 | Yes, `UploadPartCopy` with a range | Parts have 5 MiB or more, except for the last one, and there are at most 10,000 |
| NFS | Only with 4.2, `COPY`, which a server may leave out | The plugin speaks version 3, which has nothing like it |
| WebDAV | No, `COPY` takes whole files | |
| FTP, rclone | No | |

So it would help for three of seven, and needs a new function in the interface of plugins, with
a way to tell that a server cannot do it after all. This is worth a version of its own, and is
not part of this one.

Tests
- The question for adding, deleting, renaming and saving from the editor
- Several files at once write one new archive. The old one stays if the connection breaks

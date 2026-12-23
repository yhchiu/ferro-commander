# 04. SFTP: working with files

- Reading and writing with several requests on their way at once, appending, folders,
  renaming, permissions, times, links and free space
- The protocol has one number for most refusals. The plugin finds out what was wrong:
  whether something exists, is a folder, is not empty, or the disk is full
- Replacing a file on renaming is an addition of OpenSSH. With other servers the old
  file steps aside first, and is deleted only once the new one is in its place
- Servers that replace without being asked must not do so. The plugin looks first
- A rename that fails between two volumes is reported as such, so that the files are
  copied instead
- Links are created the way OpenSSH expects it, which is not what the protocol says.
  Other servers follow OpenSSH

Tests
- The common checks of all file systems, with OpenSSH and with a server that has none
  of its additions
- Links, permissions, a full disk, a second volume, names that are not UTF-8, names of
  which only the case changes
- Going on with a copy after the connection broke
- The Windows version in Wine with the same server

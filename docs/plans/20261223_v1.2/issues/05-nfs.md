# 05. NFS

- NFS 4.1, 4.0 and 3, tried in this order unless the user chooses one
- The start page is the tree of the server. With version 3 it is made up from the list
  of exports, and each export is mounted when it is needed
- The user and group are numbers in the form, by default those of the user on Linux.
  There is no password: the server believes the numbers
- Connections come from ports below 1024 if the system allows it. If not, and the
  server refuses, the message names the option `insecure`
- Links are followed by the plugin, because servers do not do that
- What the library or the protocol leave open is checked first: creating a file that
  must not exist yet, replacing on renaming, deleting files and folders with the same
  request

Tests
- The common checks of all file systems with nfs-ganesha and all three versions
- Exports, links, refusals, users, a full disk, a second disk, names that are not UTF-8
- An export for low ports only, as an administrator and as an ordinary user
- Going on with a copy after the connection broke
- The Windows version in Wine with the same server

# 03. More about files

An entry of a list can also tell when it was created and last read, which user and group it
belongs to, and which attributes Windows has for it. Before, this was the first ticket of v2.0.

- Owners are names if the system knows them, and numbers otherwise
- Linux: the time of creation if the drive has it. The name of each owner is asked for once per
  list, because the answer can come from a server
- Windows: both times and all attributes come with the list of a folder. The owner does not, so
  lists have none
- Servers tell what their protocol sends with a list: SFTP and NFS owners and the time of the
  last access, FTP owners if the list looks like that of `ls`, Samba and WebDAV the time of
  creation, and Samba the attributes. Archives tell what is written in them. Nobody asks a
  server once more for this
- The fields are optional in the protocol of plugins. Older plugins keep working, and newer
  ones work with older versions of this program

Tests
- Local files: both times, the attributes and the owner, an owner without a name, drives
  without a time of creation
- Lists of FTP servers with and without owners. The checks for all plugins compare the lists
  with what single files tell
- A plugin that does not know the fields
- With real servers: SFTP, NFS, Samba and WebDAV
- 100 000 files are listed as fast as before

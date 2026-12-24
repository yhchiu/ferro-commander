# 03. Create links

- “New link” in the menu creates links to the chosen items, usually on the other side
- A symbolic link says the whole path, or one that starts at its own folder. The latter goes
  through the real folders, because `..` in a link has nothing to do with the way that the
  user took. Between two drives of Windows there is no such path
- A hard link is another name of a file on the same drive. Folders have none
- Links lead to places in the same file system only: on this computer, on a server with links
  (SFTP, NFS), or in an archive
- It is a job like copying, with the same question if a name is taken. A link never replaces
  what it leads to, even if the folder is reached in another way
- Windows needs a right for symbolic links that few users have. The program says so, and
  what can be done about it. Copies on Windows are still files instead of links

Tests
- Relative and absolute links, folders that are links, a link next to the original, a name
  that is taken, the same hard link twice, another server
- The error of Windows and its explanation
- The dialog

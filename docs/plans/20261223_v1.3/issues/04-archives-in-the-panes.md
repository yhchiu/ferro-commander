# 04. Archives in the panes

- Enter on an archive shows what is in it, and going up from there leads back to the
  folder with the archive. Archives in archives and on servers work in the same way
- Its files are viewed, searched and copied like others. Copying them out is unpacking
- The path bar shows an archive like a folder, and paths into archives can be typed
- Opening runs in the background and can be cancelled. Passwords are asked for when they
  are needed, and are known until the program ends. Whoever leaves the field empty sees
  the names, and is asked again before contents are copied or viewed
- "Open as archive" (Ctrl+Page Down) for files with other endings, "Archive options" for
  what a plugin lets the user choose, such as the encoding of names
- An archive that another program changes is read again. While it is being written, the
  old list stays
- Tabs with archives come back as the folder with the archive
- Drives and connections can be removed although archives on them are shown
- Where nothing can be changed, the commands for that say so
- Other programs get a copy that cannot be changed, as nothing would come back

Copying
- Links in an archive stay links if the target has links
- Items are copied in the order that they are stored in, so that a solid archive is
  unpacked only once

Tests
- Jobs with a pretended archive: order, links, cancelling
- The window with archives in folders, archives, on drives and on a pretended server
- Copying from an archive on real servers, in `scripts/integration-tests.sh`

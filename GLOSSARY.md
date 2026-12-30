# Glossary

| Term | Meaning |
|------|---------|
| **VFS** | A file system the program can work with through the `Vfs` trait: the local one, or a session opened by a plugin |
| **VPath** | A normalised, absolute, `/`-separated path inside one VFS. See [ADR 0004](docs/adr/0004-lossless-path-strings.md) |
| **Location** | A VFS together with a VPath: enough to address a file anywhere |
| **Entry** | One item of a folder listing: name, kind, size, time, attributes |
| **Plugin** | A shared library that provides one or more kinds of VFS. See [ADR 0003](docs/adr/0003-plugin-abi.md) |
| **Manifest** | What a plugin declares about itself, including the fields of its connection form |
| **File type** | A kind of file that a plugin opens as a VFS, such as an archive. See [ADR 0006](docs/adr/0006-archives-as-file-systems.md) |
| **Origin** | The file that a VFS is the contents of. Servers and the local file system have none |
| **Question** | What a plugin asks the user while it connects or opens a file. No answer ends the attempt |
| **Page** | Something the user has to do in the browser while a plugin waits, such as logging in. See [ADR 0008](docs/adr/0008-login-in-the-browser.md) |
| **Keeper** | Where a plugin puts secrets that it got from a server, such as those of a login in the browser. They end up in the keyring |
| **Site** | A saved connection: a plugin plus the values of its form fields, without the password |
| **Session** | An open connection to a site |
| **Proxy server** | A server that connects to others on behalf of the program. Set once for all plugins that support it |
| **Bucket** | What an S3 storage keeps objects in. It looks like a folder at the top |
| **Object** | A file in a bucket. Its key is its whole path: there are no folders on the server, only keys with slashes |
| **Cloud drive** | The files of somebody at Google Drive, OneDrive or Dropbox. The program uses them through rclone. See [ADR 0009](docs/adr/0009-cloud-drives-through-rclone.md) |
| **Shared drive** | A cloud drive that belongs to a group instead of a person |
| **Online-only file** | A file in a folder of this computer whose contents are only in the cloud. Reading it downloads it first. Windows tells which ones these are |
| **Client ID** | What a program is registered with at a service that people log in to |
| **Marker** | An empty object whose key ends with a slash, so that a folder exists before anything is in it |
| **Volume** | A partition or disc known to the operating system, mounted or not |
| **Eject** | Unmount every volume of a drive and make the drive safe to remove |
| **Locked volume** | An encrypted volume whose password the system does not have yet. Unlocking it makes the volume inside of it known |
| **Pane** | One of the two halves of the main window |
| **Tab** | One location with its history, cursor and marks, inside a pane |
| **Waiting tab** | A tab of the last time that shows nothing yet: nobody went there since then, its folder is missing, its server is not connected, or its archive asks for a password |
| **Source** | Where the items of a tab come from: its folder, or places anywhere below it |
| **Mixed list** | A tab whose items can be in different folders |
| **View** | How a tab shows its folder: with details, brief or with thumbnails. All views share the cursor, the marks and what the mouse does |
| **Zoom** | How large the whole window is. The **text zoom** is only for texts of files in the viewer, the editor and the comparison, and comes on top of it |
| **Order** | The column that sorts a folder, and the direction. The last one is remembered for each folder. Folders without one have the usual order from the settings |
| **Icons of the system** | Those that Windows Explorer, or the theme of the desktop on Linux, has for types of files. The lists show them instead of the built-in ones if the user wants that |
| **Own icon** | One that is in the file itself, or in the program that a shortcut leads to. Only on Windows |
| **Cursor** | The highlighted entry, moved by the arrow keys |
| **Marked** | Chosen for the next operation, independent of the cursor. Without marks, operations apply to the cursor |
| **Favourite** | A place that the user wants to reach quickly: a folder anywhere, also on servers and in archives, or a site. It is called like its folder unless the user gives it a name |
| **Hint** | What appears next to the mouse when it rests on something. About files, it comes from the list, and on Windows also from the programs that Explorer asks |
| **List of files** | A text file with the names of files, one in each line. A **detailed** one also has times, sizes and permissions, a **brief** one has not |
| **Menu of the system** | The one that Windows Explorer has for files, with the commands of other programs. The file managers of Linux only have their own ones |
| **Portal** | What shows dialogs of the desktop for programs on Linux, such as the one to choose a program |
| **Visit** | A folder that the user went to, or a file that they looked at, changed or opened. The history lists them |
| **Job** | One background copy, move or delete with its progress |
| **Conflict** | A job found that a target already exists and needs a decision |
| **Overwrite safely** | Write the new file next to the old one, and replace the old one once the new one is complete. For a while there must be room for both |
| **Overwrite directly** | Write the new data right over the old file, which is lost if something interrupts it |
| **Plan** | What synchronising two folders is going to do: one step for each item that differs. Nothing happens until the user agrees to it |
| **Mirror** | Make one folder the same as another one, and delete what the other one does not have |
| **Duplicates** | Files with the same contents that take up space more than once. Other names of one file (hard links) are none |
| **Part** | One of several files, numbered from `.001`, that together are a larger one |
| **Drawing** | A picture that is made of shapes (SVG) instead of pixels, and is drawn in the size that is needed |
| **Temporary file** | What the program or a plugin writes for itself, and removes when it is not needed anymore. The settings tell where they are |
| **Room** | How much temporary files may still take. Whoever writes one asks for it first. See [ADR 0011](docs/adr/0011-room-for-temporary-files.md) |
| **Portable** | Keeping everything that the program writes for itself in a folder next to it, because there is a file `portable.txt` |

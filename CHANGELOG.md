# Changelog

What is new for people who use Ferro Commander. The first version with downloads is 1.9.0.

## 1.9.6 (2027-01-01)

Films and music on servers can play at once, without copying them first.

Films and music:

- This is off until you turn it on: “Play films and music on servers without copying them” in
  the settings, under Network. It starts an HTTP server inside Ferro Commander with the first
  film. Only this computer can reach that, and it only gives the files that you play, at
  addresses that nobody can guess
- It works with VLC, mpv, MPC-HC and other players that say that they can open addresses, and
  with every kind of server. Films that are not packed in an archive play from there, too
- Others still get a copy. So do all players if the server cannot read from the middle of a
  file. “Copy and open” in the menu of a file is for everyone who wants a copy
- VLC and mpv also get the subtitles next to a film, such as `film.srt` and `film.en.srt`
- If the connection breaks, or the server closes it during a long pause, the film goes on. If the
  server does not come back, a message says so
- Quitting and disconnecting ask first while something is playing

The window:

- The main button of dialogs, such as OK, can be on the left. The setting is under Appearance
- Below thumbnails there is a line about the file at the cursor, as in the brief view
- Pictures that go out of view and come back at once while the list scrolls no longer stay without
  a thumbnail
- In the list with details, the left and right arrows go to the first and the last item
- The name of a new folder begins with that of the item at the cursor, without the ending of
  a file. It is selected, so that typing replaces it

## 1.9.5 (2026-12-31)

Large files on servers and in archives open without waiting, and with less memory.

Version 1.9.4 was not released on its own, so
[what is new in it](https://github.com/yhchiu/ferro-commander/blob/master/CHANGELOG.md#194-not-released-on-its-own)
is new in this one as well: large files no longer fill the memory or the disk without asking.

Archives:

- Once you have been at the end of a large text in a zip or tar.gz, going anywhere in it takes
  no time. Each step back began at the start of the file before
- A tar.gz does not need temporary files anymore for going back in a file, however large that is
- Searching in archives fetches each of them once, and looks into archives in other ones last.
  When those take much room, a question says how much that is
- Before something is changed in a large zip on a server, a question says how much that moves:
  all of it is read and written again. Files that you add one after the other go in together
- Files that other programs open are fetched once. If another program has changed the copy, and
  the changes are not on the server, you choose which one to open

Texts and pictures:

- Two texts that have little in common are compared in seconds instead of minutes. If it takes
  longer, the page shows what it has found so far, and has a button to stop
- Texts with very many short lines need less than a tenth of the memory
- So do large pictures and their thumbnails. All pictures together
  take at most a quarter of what the computer has, and a message says so if one is too large

The program itself:

- It has a new icon, which looks like that of Ferro Commander for Android, but has the colours
  of this program

Fixed:

- Some long texts in UTF-8 were shown as Big5 or another encoding

## 1.9.4 (not released on its own)

Large files no longer fill the memory or the disk of this computer without asking.

Temporary files:

- All of them are in one folder, and always leave a tenth of the disk free, but not more than
  2 GB of it. The settings have a page with the folder, how much is in use, and a limit for
  those who want one. If `/tmp` is in memory, as in Debian 13, they go to `/var/tmp`
- Some archives have to be copied to this computer before they can be opened: rar, iso and
  others on a server, and packed archives in other ones. From 100 MB on, a question says how
  much that is and where it goes. The pane shows the progress and has a button to stop
- Archives that are only stored in another one are read where they are, without a copy
- An archive closes a minute after you have left it, and its temporary files go away
- If there is no room to unpack a file for going back in it, a line says why that takes long

After a sudden end:

- What was left of temporary files is removed at the next start. If files were not completely
  written, a page lists them, and you decide whether to delete them
- The program says if it had to end because there was no memory left, how much was missing, and
  what it was doing

Memory and time:

- Editing a text of 8 MB needs about 100 MB of memory instead of 3.7 GB, and no longer stalls
  while you type
- Opening a text in a packed file only unpacks the beginning, and closing the viewer ends
  reading at once. While you go to the end, it shows how far it is

Fixed:

- "The disk is full" now says which one, how much is needed and how much is free. Making and
  changing archives looks for room before it begins
- Files that are too large for FAT32 or a server have a message of their own
- Deleting a folder on a Samba share failed right after an archive in it was looked at
- Going back to a folder that was deleted showed the same error every time
- A folder on an NFS server sometimes could not be shown while somebody else made or deleted
  files in it

## 1.9.3 (2026-12-30)

More about files:

- A hint tells what is known about the file that the mouse rests on: size, times, permissions or
  attributes, owner, and where a link leads. On Windows, also what Explorer knows, such as the
  author of a document or the length of a song. The settings can turn it off
- The brief view tells the size, time and permissions of the file under the cursor
- "Write list of files…" in the menu for tools writes the names of files into a text file, with
  their time, size and permissions if you like, and with everything in subfolders

Changing things where they are:

- A second click on the name of a file renames it, as in Explorer. The settings can turn it off
- Favourites can be edited: give them names of their own, or another folder
- Drag the buttons of the toolbar to another place. Drag folders and programs there to make
  buttons of them, from the lists or from other programs. Programs have their own icon there
- Files from other programs go where you drop them: into a folder, the other pane, or a place at
  the side
- Renaming many files says what has worked and what has not, can try again or undo it, and
  begins with the values of the last time

Getting around:

- The arrow at the beginning of a path leads to all that is at the side: places, favourites,
  drives and servers
- Double clicks can open files in the viewer if it can show them. Turn that on in the settings
  under External programs
- Synchronising folders can show both sides next to each other
- "Open with…" works for folders too
- About has links to the website and for reporting bugs

Fixed:

- Scroll bars were so thin and dark that they seemed to be missing
- Copies of small files were over before anything could be seen of them
- Some long menus were cut off in small windows
- Buttons for folders and programs had two hints
- On Windows, the toolbar could not start shortcuts and programs that need the rights of an
  administrator
- Opening the filter with Ctrl+S could end the program while a screen reader was running

## 1.9.2 (2026-12-28)

- Lists can show the icons of the system: those of Windows Explorer, or those of the theme of
  the desktop on Linux. Choose them in the settings under Appearance
- With them, programs, shortcuts and icon files on Windows show their own icon. Files on
  servers and files that are only in the cloud are not opened for that and show the icon of
  their type

## 1.9.1 (2026-12-28)

- Folders on servers and in archives can be favourites, and so can connections. Servers are
  connected when you go there
- Drag favourites up and down to put them in order
- A double click on a tab lists the favourites, to go to one of them in this tab
- On Windows, "Show more options" in the menu of files opens the menu that Windows Explorer
  has for them, with the commands of other programs
- "Choose another app…" in "Open with…" leaves the choice to the system: to the dialog of
  Windows, or to that of the desktop on Linux (not on Debian 10, whose version of it is too
  old). It works for files on servers as well
- Long menus can be scrolled in small windows

## 1.9.0 (2026-12-26)

- Downloads for every version, with checksums
- An installer for Windows, in English and Traditional Chinese. It works without
  administrator rights as well, updates older versions, and can remove your settings too when
  you uninstall. The zip that needs no installation stays
- Fixed on Windows: symbolic links copied from servers and archives led nowhere if they were
  relative, and those copied from Windows to servers did as well
- Fixed: the viewer did not show the end of large files that something was still written to

## 1.8.0 (2026-12-26)

- Choose the font of the interface and the font of texts
- Make texts larger or smaller on their own in the viewer, the editor and the comparison, with
  Ctrl and the mouse wheel or `+`, `-` and `0`
- Characters of more languages, if a font on the computer has them
- Everything stays reachable in small windows
- Fixed: comparing two files as bytes sometimes started below the first rows

## 1.7.1 (2026-12-26)

- Fixed: without OpenGL, or if the window was minimized or behind others, closing it lost
  unsaved changes and stopped copies without a question

## 1.7.0 (2026-12-25)

- Select files with the mouse as elsewhere: click, Ctrl, Shift, and a frame around them
- Make columns wider, and choose the order that folders have at first. Each folder keeps its own
- Select and copy text in the viewer, and in fields with a menu
- The viewer shows documents in Markdown
- The window and all tabs come back the way they were left. Tabs on servers wait until you want
  to connect

## 1.6.1 (2026-12-25)

- Synchronising folders asks before it downloads files that are only in the cloud

## 1.6.0 (2026-12-25)

- Storage that is compatible with Amazon S3
- Google Drive, OneDrive and Dropbox through rclone, with login in the browser
- Files that are only in the cloud are marked, and not downloaded without a question

## 1.5.0 (2026-12-24)

- Permissions, times and attributes of many items at once. Copies keep them
- Symbolic and hard links, the contents of the trash, and encrypted drives (LUKS) on Linux
- Drag files to other programs on Linux
- Texts of any length and SVG pictures in the viewer
- Settings next to the program, for USB drives

## 1.4.0 (2026-12-24)

- Synchronise folders, find duplicates, calculate and verify checksums
- Compare two files, and merge the differences of texts
- Programs in colours, replacing, and going to a line in the editor
- Cut files into parts and put them together again

## 1.3.0 (2026-12-24)

- Archives like folders: open, search, extract, make, change and test them

## 1.2.0 (2026-12-23)

- SFTP, NFS and WebDAV, and proxy servers
- Install, turn off and remove plugins in the settings

## 1.1.0 (2026-12-23)

- Views with names only and with thumbnails, a list of all files in subfolders, and quick view
- Resume interrupted copies, and verify them
- Change names in the list, other programs for files, and keys and a toolbar of your own
- Locked and named tabs
- Drag files to other programs on Windows

## 1.0.1 (2026-12-23)

- Overwriting a file keeps the old one until the new one is complete, also on FTP servers
- A report if the program crashes, which stays on the computer

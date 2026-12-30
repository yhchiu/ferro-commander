# 07. Saying which disk is full

- The message has the place, how much is needed if that is known, and how much is free: "There is
  no room in the folder for temporary files, /var/tmp: 5.1 GB are needed, 1.0 GB are free"
- It tells apart the folder for temporary files, the target and a server
- Before an archive is made or changed next to the old one, the program looks for room, as for
  copies. The size is not known before, so it counts what goes in unpacked and says "up to"
- Some clouds, such as OneDrive, seem to need the size of a file before they take it. From its
  source, rclone then keeps all of it in the folder for temporary files first. So room is looked
  for there as well when an archive is made on such a cloud
- WebDAV servers can have a limit for one file. That is a message of its own, not a full disk
- For temporary files, the message leads to the settings

Tests
- Each of the three kinds, with and without known sizes, in both languages
- Making and changing zip, tar and 7z archives without enough room, on this computer and on a
  server. The old archive stays as it was
- WebDAV answers 413 and 507

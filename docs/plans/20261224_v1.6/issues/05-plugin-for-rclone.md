# 05. A plugin that uses rclone

- Finds the rclone that the user has installed. If there is none, or it is too old, the
  message says how to get it on this system
- Starts it when it is needed and ends it with the connection, also if the program crashes
- Browsing, reading, writing, renaming and deleting like on other servers, and free space
- Windows 7 and Debian 10 need not be able to use this. Everything else in the program has
  to work there as before, with the plugin in place

Tests
- Finding rclone, versions, and what is said if it is missing or too old
- The checks for all file systems, with the real rclone
- Nothing is left running after the connection has ended, and after the program was killed
- Failures while uploading, large files, special names

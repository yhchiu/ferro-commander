# 10. Settings next to the program

- With a file `portable.txt` next to the program, the settings, sites, history, thumbnails,
  reports and installed plugins are in the folder `settings` there. What the file contains does
  not matter. `--config` still comes first
- Passwords stay in the keyring of the computer, because there is no safe place for them on a
  drive that others may find
- The disk may be only for reading. The first setting that is changed gives a notice, further
  ones do not. That the history cannot be written is only logged
- The settings tell where they are kept

Tests
- Which folder is used with and without the file
- A copy of the program finds a plugin in the folder next to it, on Linux and Windows
- The notice comes once, and everything else goes on
- The package from a read-only disk on Debian, and with its settings next to it on Windows

# 03. Tests for the installer

- `scripts/test-installer.sh` in Wine set to Windows 7
  - The same files as in the zip, and the program finds its plugins
  - An update from a version with another file, and one into another folder
  - The program runs: nothing is changed
  - Folders, registry and menus are the same as before after it was removed, and settings are
    still there. With the choice to remove them, they are gone
  - With the mouse and the keyboard, in both languages
- The checks on GitHub install both packages on a real Windows

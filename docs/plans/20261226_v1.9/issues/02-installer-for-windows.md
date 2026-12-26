# 02. An installer for Windows

- One for 64 and one for 32 bits, made by `scripts/build-windows.sh` from the files of the zip
- For everybody on the computer, or without administrator rights only for the user
- An entry in the start menu and one on the desktop can be chosen. An update keeps the choice
- An older version is replaced, also in another folder, without files that the new one does
  not have. Settings stay
- While the program runs, the installer asks to close it, instead of leaving half of a version
- The entry in the settings of Windows shows version, size and icon, and removes everything.
  Settings are only removed if the user asks for it
- English and Traditional Chinese
- Without questions: `/S`, with `/AllUsers`, `/CurrentUser` and `/D=FOLDER`
- It tells that Windows is too old, or that the other package is needed, before it does anything

Tests: see [03](03-tests-for-the-installer.md)

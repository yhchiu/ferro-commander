# 05. Drives that a password protects

- On Linux, drives with LUKS appear in the sidebar with a lock. A click asks for the
  password, and then opens the drive in the active pane. UDisks2 does the work, so what else
  it can open works as well
- If the password is wrong, the program asks again. It is not kept anywhere
- Instead of “Unmount”, there is “Lock”: it unmounts the drive and locks it again. Ejecting
  does the same before the drive is turned off
- A drive that has no file system directly inside is locked again. If that is not possible,
  there are logical volumes in it, which appear on their own
- UDisks2 has no error of its own for a wrong password, only a text that depends on the
  version. Both are known
- On Windows, a drive of BitLocker has a letter from the beginning, and Windows asks for the
  password when the drive is opened in the Explorer. Nothing changes there

Tests
- The dialog, a wrong password, locking: with a stand-in for the drives
- With the real UDisks2 and an encrypted disk image: nothing in it, a wrong password, files
  in use, other programs that unmount the drive, ejecting. This needs a kernel with
  `dm-crypt`. `scripts/volume-tests-vm.sh` runs the tests in a virtual machine with Debian 13
  or 10
- On Debian 10, UDisks2 needs the package `libblockdev-crypto2` for this. `udisks2`
  recommends it, so it is usually there

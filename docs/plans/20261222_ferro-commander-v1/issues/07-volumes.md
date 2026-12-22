# 07. Removable volumes

List, mount, unmount, eject and hot-plug notification: UDisks2 on Linux, the
volume and configuration-manager APIs on Windows.

Tests
- Unit: decisions that do not need hardware
- Integration: real `udisksd` with a loop device; needs root, so opt-in

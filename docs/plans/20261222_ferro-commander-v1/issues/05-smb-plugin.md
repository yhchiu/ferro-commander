# 05. Samba plugin

SMB 2/3 in pure Rust, so the same plugin works on both systems without
`libsmbclient`. The root lists the shares of a server.

Tests
- Integration: against `smbd`, loaded through the plugin host

# 09. Compatibility and version 1.2.0

- The packages contain all five plugins, and their tests load each of them: in Debian 10,
  Debian 13, Ubuntu 24.04 and in Wine that claims to be Windows 7
- `ferrocmd --plugins` lists the plugins with their versions, and fails if one cannot be
  used. The package tests need it, and so does everyone who has to find out why a plugin
  is not there
- No library needs functions that Windows 7 does not have
- Version 1.2.0

Tests
- With each protocol in the window: connecting, moving a folder there, searching for text
  in it, copying it back, and deleting it
- All tests with real servers, in one run of `scripts/integration-tests.sh`

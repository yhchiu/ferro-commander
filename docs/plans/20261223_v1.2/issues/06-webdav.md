# 06. WebDAV

- Encrypted unless the address starts with `http://`. Complete addresses can be typed
  into the first field, and the start page of a server may refer to another folder on it
- Logging in the "basic" and the "digest" way, whichever is the better one that the server
  offers. The user is asked if something is missing or wrong
- Unknown certificates are shown and confirmed like those of FTP servers. Both plugins
  share the code, in the new crate `ferro-net`
- The protocol has no way to append. The file system says so (`Caps::WHOLE_FILES`), and
  copies that broke off start over
- The time of files can only be set with ownCloud and Nextcloud, which have a way of
  their own. The free space is shown if the server has a quota
- Cookies are kept, because Nextcloud checks the password with every request otherwise.
  That made the common checks nine times slower
- Addresses with another scheme than the usual one of a plugin keep it, so that
  `http://` and `ftps://` are not lost on the way to the plugin

Tests
- The common checks of all file systems, with Apache over HTTP with "basic" and over
  HTTPS with "digest"
- Questions, redirections, refusals, uploads that are given up, a full disk, servers that
  send files only from the beginning
- Once by hand with Nextcloud 31, with times and a quota
- In the window: an address, an unknown certificate, logging in and copying
- Going on with a copy after the connection broke
- The Windows version in Wine with the same server

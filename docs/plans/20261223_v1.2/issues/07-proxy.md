# 07. Proxy servers

- One setting for all plugins that support it: FTP, SFTP and WebDAV. HTTP (`CONNECT`) and
  SOCKS version 5, both with or without a password. A server can be set to go without it
- Plugins say in their manifest that they heed the setting, and get the address with
  their other values (`keys::PROXY`)
- The proxy server looks up all names. Servers behind it can have names that nobody else
  knows
- FTP: data connections take the same way, to the server that was asked for and not to
  the address it claims. Active mode is not possible, so passive mode takes its place
- Refusals say that they come from the proxy server and why, so that nobody looks for the
  fault in the password of the other server
- The password is kept by the system like those of servers, once the settings are closed

Tests
- The conversation with both kinds of proxy servers, byte for byte, with refusals
- The common checks of all file systems with each of the three plugins, through Squid and
  microsocks, to servers in a container that nothing else leads into. One of the FTP
  servers does not know `EPSV`
- In the window: the settings, the password in the keyring only, a hidden server, and the
  same server without the proxy

# 02. Plugins can log in with the browser

Needed for services that do not take passwords from programs. The decisions are in
[ADR 0008](../../../adr/0008-login-in-the-browser.md).

- Two new members of the table with which a plugin asks the user: `browse` opens a page and
  waits, `keep` puts secrets into the keyring. Older plugins and programs lack them and keep
  working with newer ones
- The window says that it waits for the browser. The page can be opened again and its address
  copied, for another browser. Closing the dialog ends the waiting
- Whether the login is kept is asked like for passwords, in the form
- New secrets replace the old ones in the keyring at once, as long as the connection exists,
  but only if the connection is saved with them
- `ferro_net::login` does what is the same for all services: the address the browser comes
  back to, the exchange of the code, and new tokens before the old ones expire

Tests
- Tables of older and newer hosts
- Waiting, giving up, failing meanwhile, and secrets as long as the session exists, through
  the interface
- Logging in to a service that the test plays itself: the right way, with a wrong number, when
  the user refuses in the browser or gives up in the program, expired and replaced tokens
- In the window, with the example plugin: waiting, giving up, going on, and connecting again
  with secrets that were replaced

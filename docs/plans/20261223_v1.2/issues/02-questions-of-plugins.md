# 02. Plugins can ask the user while they connect

Needed for the keys of unknown SSH servers, for passwords that turn out to be
necessary, and for logins in several steps.

- `connect_asking` is a new last member of the table of a plugin. Older plugins do
  not have it and keep working, and so do new plugins in older versions of the program
- A question has a title, a text, something to compare, fields, and values to remember
  for the next connection. It appears in place of the connection form
- Cancelling closes the form and tells the plugin, which waits meanwhile
- Values of fields that are also in the form are kept with the connection, passwords
  only in the keyring and only if the user wants it
- A plugin that asks for passwords says so. Then a saved connection starts at once

Tests
- Tables of older, newer and other plugins
- Questions, answers and refusals through the library of the example plugin
- In the window: cancelling, a risky question that Enter does not answer, a password
  that is asked for, refused, asked for again and kept

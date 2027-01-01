# 03. Playing films and music from servers

Enter or a double click on a film or a song on a server plays it, without a copy.

- That is so if the usual program takes addresses. Under "Open with", too, each program gets the
  address or a copy, whichever it can use
- The menu of such a file has "Copy and open" for a copy nevertheless, such as for a slow network
- The setting "Play films and music on servers without copying them" is on. Without it, everything
  is as in 1.9.5
- Files in archives on servers are played if they are not packed, which is known from the list.
  Packed ones are copied, as now. So are files that are packed on this computer
- Before the player starts, the end of the file is read once. If the server cannot do that, or has
  not done it after five seconds, the file is copied
- If the player has asked for nothing after ten seconds, a message says so and offers a copy. That
  is for programs that only claim to take addresses, and for proxy servers in their own settings
- If a copy of the file is there already, that is opened
- Drives of this computer and Windows shares are opened as before

Tests
- End to end: a film, a song and a text on a server; usual programs that take addresses and that
  do not; "Open with", "Copy and open", the setting; packed and not packed in a zip, a tar and an
  archive in another one; a copy that is there already
- End to end: a server that cannot read from the middle, one that is too slow, and a player that
  asks for nothing
- The server counts what it sends: playing the start reads a few MiB, and there is no temporary file
- With real servers: the start and two other places are the same as in the file, for all protocols
- Pictures of the menu, the setting and the messages in both languages

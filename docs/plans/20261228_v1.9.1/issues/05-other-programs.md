# 05. The dialog of the system for programs

- "Open with…" has a button "Choose another app…", which leaves the choice to the system
- On Windows that is the usual dialog, in front of the window
- On Linux it is the one of the desktop portal, if there is a portal of version 3 or later.
  Older ones, such as in Debian 10, open the file themselves after the same choice was made
  a few times
- Files of servers are fetched first, as for all other programs

Tests
- The button with a system that has a dialog and with one that has none
- A file on a server
- What the portal is asked, with a stand-in on a bus of its own (`scripts/portal-tests.sh`)
- The real portal in a virtual desktop, by hand

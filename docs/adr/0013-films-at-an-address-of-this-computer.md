# 0013. Players read films at an address of this computer

Status: accepted

## Context

Other programs want files. For a film on a server, the program copied all of it first, however
large it is. Players go to any place in a film, and read only what they show. They need a way to
ask this program for a part.

Options considered:

- **A virtual disk**, with FUSE on Linux and WinFsp on Windows. Every program could open the files.
  But Windows needs a driver for that, and the older systems among the desktops of Linux need a
  package that not all have. It is on the list for later versions
- **Playing while the file is copied.** An mp4 with its index at the end does not start before the
  copy is complete, and the copy needs the whole room
- **A pipe.** Players cannot go back in it, and the same mp4 does not play at all
- **The address of the server itself.** Players would need the password, which would be in their
  command line, and they do not know all servers
- **HTTP inside this computer.** The common players read from such addresses, and ask for parts.
  Nothing has to be installed

[The plan for 1.9.6](../plans/20270101_v1.9.6/spec.md) has what was tried, and more ways.

## Decision

`ferro_net::service` is a small HTTP server that gives files that somebody has offered, and nothing
else. It is off until the user turns on the setting for it, and then it starts with the first film.

- **Only this computer.** All parts of the program open ports with one function, which refuses
  every address that is not of the own computer. A test looks through the code for others. On
  Windows nobody can take the port over, because `SO_EXCLUSIVEADDRUSE` is set
- **Only who knows the address.** Each file has one with 32 random bytes. What the host is called
  in a request has to be this computer, so that no page on the web can get there through a browser
- **Only this user.** Everybody can see the command lines of players on Linux. There, the user at
  the other end is looked up in `/proc/net/tcp`, and if the system does not tell, the service does
  not start. On Windows, only administrators can open the programs of others to see that. The
  automatic tests try it on a real one
- **Only one answer for each connection**, a thread for each, and at most 16 of them. Blocks of
  64 KB go from the file to the connection, and nothing is read ahead. So the player decides how
  much is read, and the memory does not grow. When it closes the connection, reading ends
- **It knows nothing about servers or archives.** It gets a name, a size and a function that reads
  from a place on. Whoever offers the file decides what to do when that fails

## Consequences

- There is an HTTP server in the program, which some people do not want. The setting says so, and
  while it is off, films are copied as before
- Programs that do not take addresses still get a copy, and so do all files that are not films or
  music
- An address is only good until the program ends. A player that is still open then cannot go on
- The code that reads requests is the same as for logins in the browser, see
  [ADR 0008](0008-login-in-the-browser.md)

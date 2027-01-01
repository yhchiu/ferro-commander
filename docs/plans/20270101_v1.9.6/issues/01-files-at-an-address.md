# 01. Files at an address of this computer

A service inside the program gives files of any file system to other programs, by HTTP.

- It starts with the first file, at a free port of `127.0.0.1`, and ends with the program. It never
  listens at an address that other computers can reach, and no other program can take its port
- Each file has an address of its own with 32 random bytes and its name at the end, which is what
  players show. The address never has the server, the path or the user
- `GET` and `HEAD`, with and without a part: from a place to the end, between two places, and the
  last bytes. What lies behind the end is refused as the standard says
- Nothing is read from the server before somebody asks, and not more than one block ahead of what
  the other program takes. If it closes the connection, reading ends at once
- Requests are refused that name another host, so that no web page can get there through a browser
- On Linux, requests from other users are refused. `/proc/net/tcp` has the user of a connection.
  On Windows, only administrators can see the command lines of others, which the automatic tests
  check
- At most 16 connections at the same time. Whoever sends half a request has 10 seconds
- What opens and reads the files is a part of its own that knows nothing about HTTP

The way back from the browser for logins is such a service already, see
[`crates/net/src/browser.rs`](../../../../crates/net/src/browser.rs). Both read requests with the
same code. Why there is a service, and no file system of its own, is in
[ADR 0013](../../../adr/0013-films-at-an-address-of-this-computer.md).

Tests
- Unit: all kinds of parts, also of an empty file and one of more than 4 GB; names with spaces,
  signs and letters of other scripts; a wrong address, another host, another method, half a request
- Integration: a program that reads slowly or stops does not fill the memory; ten connections at
  the same time; a file system that counts what it reads shows that a closed connection ends it
- A request from another user, on Linux. Only where the tests may become one
- No line of the program listens at anything but the address of the own computer
- In the automatic tests on a real Windows, with its firewall on and its questions too: a file
  goes through the service, and there is no new rule for the program afterwards

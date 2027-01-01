# Ferro Commander v1.9.6: films and music right from servers

Opening a film on a server plays it at once, without a copy of it on this computer. Going to
another place in it works as well, also for films in archives on servers. This has to be turned
on, as it starts a small HTTP server inside the program.

There are also three small changes of the window: where the main button of dialogs is, more about
the file below pictures, and two more keys in the list with details.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## What there is, and what is missing

As of 1.9.5.

| Wish | Today | Ticket |
|------|-------|--------|
| Seeing what is in a zip on a server | Works without a copy. A zip of 1 GB with 2001 files: 0.6 to 5 MB for the list, 0.1 to 0.3 MB for a small text in it | |
| Large files in the own viewer | Work without a copy | |
| Films and music with another program | The whole file is copied first, however large it is | [01](issues/01-files-at-an-address.md), [02](issues/02-programs-that-take-addresses.md), [03](issues/03-playing.md) |
| A long pause, or a connection that breaks | Cannot matter, as there is a copy | [04](issues/04-pauses-and-broken-connections.md) |
| Subtitles next to a film | Missing. Only the film is copied, so the player does not find them | [05](issues/05-subtitles.md) |
| The main button of dialogs on the left | Missing. It is always on the right | [06](issues/06-main-button.md) |
| More about a file while looking at pictures | Partly. The brief view has a line for that, the thumbnails do not | [07](issues/07-about-a-picture.md) |
| To the first and last item with the arrows to the sides | Missing in the list with details, where these keys do nothing | [08](issues/08-arrows-to-the-sides.md) |
| A new folder called like the item at the cursor | Missing. The field for the name is empty | [09](issues/09-name-of-a-new-folder.md) |

Ticket 03 needs 01 and 02. 04 and 05 need 03. The last four need nothing.

Windows shares that are opened as `\\server\share` are files for every program, so they already
play without a copy. This plan is about the servers that plugins connect to.

## Decisions

- **The player gets an address of this computer.** Ferro Commander reads from the server, and
  hands that on at an address such as `http://127.0.0.1:49152/…/film.mp4`. This needs nothing to
  be installed, and is the same on Windows 7 and on Debian 10. File systems that exist only in a
  program would work with all others, but need a driver on Windows, and rights that not
  everybody has
- **Only for films and music.** They are large, their programs go to places in them, and they are
  not changed. Everything else is still copied, because other programs want files
- **Who cannot play from an address gets a copy.** So it is for programs that are not known to
  take addresses, for servers that cannot read from the middle, and for films that are packed in
  an archive. Going to the end of those leads through all of them, which takes as long as a copy
- **Nobody else can read the file.** The address is only good on this computer, for one file, for
  reading, and until the program ends. It has letters that cannot be guessed. As others can see
  the command lines of all programs on Linux, requests from other users are refused there
- **Off until it is turned on.** The setting says that the program then has an HTTP server inside,
  who can reach it, and what it is for. As long as it is off, nothing listens, and films are
  copied as in 1.9.5. When it is on, the menu of a file still has a way to get a copy
- **No question from the firewall.** Windows asks about programs that listen for other computers.
  The service only listens at `127.0.0.1`, and only from the first film on. The automatic tests on
  a real Windows check that this brings no rule to the firewall
- **What reads from servers does not know about HTTP.** So a virtual disk can use it later, see
  below

## Trials

With a film of ten minutes and 1 GB, and real servers on the same computer. The program that
played was ffmpeg, and a part of this program that is not in the repository gave it the addresses.

| Where the film is | First picture | To another place | Read for that |
|-------------------|---------------|------------------|---------------|
| SMB, FTP, SFTP, NFS, WebDAV, S3 | 0.1 to 0.2 s | 0.2 to 0.3 s | 4 to 37 MB |
| Not packed in a zip, on SMB, FTP and SFTP | 0.1 to 0.2 s | 0.2 to 0.3 s | 4 to 34 MB |
| Packed in a zip, on the same | 4.4 to 4.7 s, and all of it is read | 0.4 s | 29 to 46 MB |

The last row is why packed films are copied: with a usual network, reading all of it takes
minutes, in which a player shows nothing.

With mpv 0.37 and VLC 3.0.20 on Linux:

- **Both play from such an address**, show the name of the file, and go to other places: mpv
  within 0.1 seconds, VLC within 0.6. After a pause they go on
- **Both ask for the part from a place to the end**, and close the connection when they go
  somewhere else. So the service has to stop reading from the server at once. mpv reads ahead
  by up to 160 MB, VLC by 25
- **A proxy server in `http_proxy` breaks it.** Both ask the proxy for an address that only
  exists here, and play nothing. With `no_proxy=127.0.0.1` for the player, they do
- **Subtitles** can have an address, too: `--sub-file` of mpv and `--input-slave` of VLC
- **Another user** of the computer was recognised with `/proc/net/tcp` and refused

The same with the finished program, on Linux:

- **Enter on a film on a Samba share** starts mpv and VLC, and both show the film and the subtitle
  next to it. There is no temporary file. Quitting asks first
- **The start and two other places** of a file, each followed by going away, move 7 to 26 MiB from
  each of the six servers, no matter whether the file has 256 MiB or 1 GiB. The limit in the tests
  is 44 MiB
- **A connection that breaks** in the middle does not matter with any of them: the player gets
  everything up to the end

What systems know about programs:

- **Linux**: a program with `%u` or `%U` in its entry takes addresses. mpv, Celluloid and Totem
  have that. Some also list the protocols in `X-KDE-Protocols`
- **Windows**: programs that take addresses
  [should say so](https://learn.microsoft.com/en-us/windows/win32/shell/app-registration) with
  `UseUrl` or `SupportedProtocols`. mpv-install does. The installer of VLC does not, although VLC
  takes them, also with the `--started-from-file` that is in its command line there. So a list of
  players that are known to do it is needed as well

Not tried: players on Windows. What is said about them comes from their code and installers.

## Firewalls and programs against viruses

- **The firewall of Windows**: [RFC 8252](https://www.rfc-editor.org/rfc/rfc8252.txt) says that
  listening at the address of the own computer is allowed by its usual rules, and
  [somebody who tried it](https://www.coder000.com/post/windows-dev-setup-ports-and-firewall) got
  neither a question nor a rule. Microsoft has no page that says so
- **Others can ask.** The firewall of Comodo can
  [watch connections inside the computer](https://help.comodo.com/topic-72-1-623-7737-.html) too.
  ESET has
  [blocked a server at `localhost`](https://emby.media/community/topic/32956-emby-server-partly-inaccessible-eset/page/4),
  which worked at `127.0.0.1`. If a player cannot reach the service, the user gets a copy
- **It is not the first one.** Logins in the browser and rclone have used the same kind of address
  since 1.6

## Other ways

| Way | Why it is not in this version |
|-----|-------------------------------|
| A virtual disk on Linux, with FUSE | The best one for later. In a trial, users without special rights had it within 4 ms, mpv went to other places of an mp4 in 0.07 seconds, and every program could open the files. It needs the package `fuse`, which not all desktops of Debian 10 have |
| A virtual disk on Windows, with WinFsp | Needs a driver. That is fine for those who have it already, for rclone for example, but not for everybody |
| The Cloud Files of Windows | Only since version 1709 of Windows 10, and [reading only the parts that are needed is not supported](https://learn.microsoft.com/en-us/windows/win32/api/cfapi/ne-cfapi-cf_hydration_policy_primary) |
| Paths of Windows, such as `\\server\share` | Only for SMB. Windows does not connect to one server with [two accounts at the same time](https://learn.microsoft.com/en-us/troubleshoot/windows-server/networking/cannot-connect-to-network-share). Has to be tried on a real Windows first |
| Playing while the file is copied | An mp4 with its index at the end does not start before the copy is complete, and the copy needs the whole room |
| A pipe to the player | The same mp4 does not play at all, and there is no way back |
| The address of the server for the player | Its password would be in the command line, for other programs to see |
| A player inside this program | Much larger, and not the one the user likes |

The first two are on the list for [later versions](../20261229_v2.0/spec.md#later-versions).

## When it is done

- The tasks with large files get one more for each server: playing the start and two other places
  of a film there. That may move 44 MiB at most, however large the film is, and writes no
  temporary file
- The readme tells about both in its first lines: looking into archives on servers, and playing
  from them, without a copy. It says where to turn the second one on, and what that starts
- What needs Windows with real players is on the list of tests that are done once at the end
- The version is 1.9.6, and the changelog has what is new

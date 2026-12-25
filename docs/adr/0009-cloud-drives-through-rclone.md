# 0009. Google Drive, OneDrive and Dropbox are used through rclone

Status: accepted. Replaces the part of
[ADR 0007](0007-cloud-storage-over-http.md) about these three services. S3 stays as it is
described there.

## Context

ADR 0007 planned a plugin for each service, which speaks to it directly. For that the
program has to be registered with every service, in the name of a person. Google has to
examine it before others can use it with all of their files, and all three interfaces have
to be followed as they change.

[rclone](https://rclone.org) is a free program that knows these services and many more. It
is registered with them. It was tried in versions 1.65.2 to 1.76.1, in December 2026, with
servers that the trial played itself, and its source code was read. No accounts were used.

There are two ways to let another program use its files:

| | `rclone serve webdav`, with our WebDAV plugin | Its remote control, `rclone rcd` |
|---|---|---|
| The connection breaks during an upload | What has arrived is stored under the name of the file | Nothing is stored |
| When it says that a file is there | Without its cache when that is true, with the cache 7 s too early | When it is true, after comparing size and checksum |
| The time of a file | A second request. Dropbox refuses that | Comes with the upload |
| A large file for OneDrive | Is written to the temporary folder first | Is sent as it comes |
| Logging in | Not possible, needs another program | Part of it |

An upload with the remote control works like this: rclone gets an address, and fetches the
file from there (`operations/copyurl`). The plugin is the server at that address. So rclone
knows the size, the time and the name beforehand, and notices if something is missing.
Without the size it takes the beginning of a small file for all of it.

## Decision

One plugin for the three services runs the rclone that the user has installed, and uses its
remote control.

- **Version.** 1.75.2 or later. Files can be used with much older ones, but only since
  1.75.0 the plugin gets to know the page for the login and can end it, and 1.75.2 closes a
  hole there (CVE-2026-116194). Debian 13 and Ubuntu 26.04 have 1.60.1, so the message for
  Linux names the script of rclone, and not the package manager
- **When copying is finished.** When rclone says so. This is after the service has
  confirmed the file and rclone has compared the checksum, if the service knows one. The
  plugin finds out the size of small files before it begins
- **Login.** rclone asks step by step, and the plugin passes that on: the page for the
  browser with `browse`, and what follows, such as the choice of a shared drive, as
  questions. rclone keeps its settings in memory only. The plugin fetches the tokens from
  there, also when they are replaced later, and gives them to the keyring with `keep`. The
  settings that the user has for rclone are neither read nor changed
- **Only for this program.** The server listens at `127.0.0.1` on a port that is free, and
  needs a password that is made anew for every start. rclone gets it in its environment,
  which other users cannot see, and not on the command line, which they can. The address
  from which rclone fetches files has a random part and is good for one file
- **Ending.** The connection ends rclone. If the program crashes, the system does: with
  `PR_SET_PDEATHSIG` on Linux, and with a job object on Windows

## Consequences

What it saves: no registration and no examination, much less work, and others follow the
changes of the services.

What it costs:

- Users have to install and update another program
- It does not work on Windows 7, since rclone needs Windows 10. The rest of the program is
  not affected
- **Google Drive will need a client ID of the user.** Google wants money for requests that
  use the one of rclone. rclone has
  [announced](https://forum.rclone.org/t/google-drive-and-google-photos-users-action-required/54005)
  in July 2026 that it is going to be turned off, “later in 2026”. On 24 December 2026 it
  still led to the login page. The form has fields for a client ID, and the plugin asks for
  one before the login. A registration of our own would not help, since Google would want the
  money from us
- What rclone cannot do is not possible: telling apart files of the same name on Google
  Drive, going on with an upload that broke off, and changing the time of a file that is
  already there
- Documents of Google are exported, such as to `.docx`. Their size is not known before. If
  an export breaks off, the answer of rclone just ends, so the plugin asks it afterwards
  whether that was all
- We depend on the remote control staying as it is. The tests run with a real rclone

# 0006. Archives are file systems that plugins open from a file

Status: accepted

## Context

An archive should be usable like a folder: open it, copy out of it, copy into it,
wherever the archive itself is. The formats should come from plugins, with the same
interface as network protocols, so that more can be added later.

The interface of [ADR 0003](0003-plugin-abi.md) can only connect to something that a
form describes. An archive plugin needs access to a file instead, which may be on a
server that another plugin talks to. Changing one item in an archive usually means
writing the whole archive again. And in many formats the data is compressed as one
piece, so that what is in the middle can only be reached by unpacking everything
before it.

## Decision

### Interface

A plugin names the types of files it knows in its manifest, and gets a new optional
function `open_file`. The host hands over the file system that the file is in, and
the path of the file. This file system comes as a session with the table of functions
that a plugin offers to the host, only with the roles reversed. So the plugin can read
parts of the file, find other parts of a split archive next to it, and write a new
version, without a single new function for any of that. In Rust, both sides just see
the `Vfs` trait.

The result is an ordinary session. The program cannot tell an archive from a server,
except that `Vfs::origin` names the file that it is in.

### Changes

All changes in a session take effect together with `sync`. If the session ends before,
the file stays as it was. The plugin writes the new version next to the old one and
replaces that at the end.

The program does not work with such sessions directly. `OpenedFile` opens the file
again if it has changed, and carries out single changes at once. For several changes
that belong together, `Vfs::begin` gives a job a session of its own, while everybody
else still sees the old contents. Only one at a time can exist, so that no change gets
lost.

What is not changed is copied to the new version as it is, still compressed and
encrypted. The old file has to be closed before the new one takes its place, because
Windows would refuse that otherwise. So `OpenedFile` closes its own session when the
plugin asks for the replacement, and opens the new version the next time something is
needed.

Not every archive can be changed. The plugin says so for a type of files in its
manifest, and for a certain file in the abilities of the session, so that the program
can refuse at once and not at the end.

A new archive is such a session as well, which can only get longer. A job that moves
files deletes the originals only after `sync`.

### Passwords

The plugin asks when the archive is opened, if anything in it is encrypted, and finds
out at once whether the password is right. Without a password, what can be seen is
shown, and reading encrypted files fails. Asking later, when a file is read, would
mean that thumbnails or the quick view could bring up questions at any time.

Passwords of archives are kept as long as the program runs, so that the archive can be
opened again, and are never stored.

Not everybody who opens an archive wants the same answers. Whoever tests it must not go on
when the plugin asks whether to show what is left of a damaged one, and a search must not
bring up a question for every archive on the way. Both open the archive for themselves, so
that their answers are not those of the panes.

### Programs for RAR and rare formats

The license of the only complete code for RAR does not allow it to become a part of a
program under the GPL, but unrar and 7-Zip may be started as programs of their own. The
plugin does that, for RAR and for every format that nothing else in it knows. The package
for Windows contains 7-Zip. On Linux, the plugin looks for programs of the system, checks
that 7-Zip has the code for RAR, which Debian leaves out, and otherwise asks the user to
install one.

- The listing gives names, sizes and the order of the data. The contents come through a
  pipe, one file after the other, so that one run of the program is enough for a whole
  archive and nothing is unpacked to the disk
- A run begins at the file that is read, unless the archive is one piece. If names are
  given to a program, they are in a file, because the command line is limited
- A program that is told to unpack everything mixes up nothing only if the sizes in the
  listing are right. Where there is any doubt, such as with links, unknown sizes or a
  complaint that cannot be assigned to a file, every file gets a run of its own
- Passwords are typed into the program, since other users can see its arguments
- Complaints are read while the data arrives, so that a damaged file fails at its end and
  not only when the program does. Checksums are compared if the listing has them
- Names are never used for files on the disk

### Temporary files

- An archive on a server is not copied as a whole. The plugin reads the parts that it
  needs
- An archive in another archive is copied to a temporary file first, because reading
  from the middle would mean unpacking everything before it again and again. The same is
  true for formats that need a program of their own, which can only read local files
- Data that is compressed as one piece is unpacked from the beginning to the end
  without a temporary file, as long as files are read in the order they are stored in.
  This is the order in which they are listed. Only if somebody goes back, the unpacked
  data is kept, up to a limit in memory and otherwise in a temporary file
- A new archive is written right to its place, also on a server. Only formats that are
  completed at their beginning, such as 7z, are written to a temporary file first if the
  server does not allow going back
- Temporary files are deleted by the system if the program ends in any way, where that
  is possible, and otherwise when the archive is closed. Copies for programs of their own
  need a name, so they stay behind if the program is killed

## Consequences

- Plugins for version 1.2 and before still work. They have no such function
- Changing a small file in a large archive takes as long as copying the archive, and
  needs room for both versions
- A job that is cancelled leaves an archive as it was, not with half of the files. A move
  into an archive deletes the originals only after the archive is complete
- A plugin that opens files can read everything that the program can. It could do so
  before, as plugins run with the rights of the program

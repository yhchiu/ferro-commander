# Ferro Commander v2.0: lists and layout

The user decides what lists show, in which order and colours, and how the window is divided.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## What there is, and what is missing

As of 1.9.2.

| Wish | Today | Ticket |
|------|-------|--------|
| Other columns | Missing. There are four: name, extension, size and time of the last change | [01](issues/01-choosing-columns.md), [02](issues/02-columns-with-the-mouse.md) |
| Sorting by several columns | Missing. Equal items are sorted by name | [03](issues/03-several-columns.md) |
| Panes above each other | Missing. They are always side by side | [04](issues/04-panes-above-each-other.md) |
| A tree of folders | Missing | [05](issues/05-folders-of-the-tree.md), [06](issues/06-tree-in-the-sidebar.md) |
| Colours for kinds of files | Partly. Icons have fixed colours, names have none | [07](issues/07-colours-of-files.md) |
| Own colours of the interface | Missing. There is a light and a dark theme | [08](issues/08-colours-of-the-interface.md) |
| Never showing some files | Partly. Only hidden files can be left out | [09](issues/09-files-to-ignore.md) |
| Folders and archives with a million files | They work, but need 568 MiB, and 785 MiB while they are copied | [10](issues/10-smaller-lists.md) |

Tickets 01 to 03 need what lists learn about files in
[v1.9.3](../20261230_v1.9.3/issues/03-more-about-files.md). 02 and 03 need 01, and 06 needs 05.
Ticket 10 changes how lists are kept, so it comes first. The others can be done in any order.

## Decisions

- **One choice of columns for all lists.** Double Commander has sets of columns that are
  chosen for each tab. One set is easier to understand, and narrow panes leave columns out by
  themselves
- **Widths of columns are still not saved.** That was decided in v1.7. Which columns there are,
  and their order, is part of the settings
- **Only what is known without opening each file.** Lists of 100 000 files must not get slower,
  so a column shows what comes with the list of the folder. The owner of a file on Windows does
  not, so lists do not show it there. The same goes for the length of songs or the size of
  pictures
- **The tree is a page of the sidebar.** It takes the place of the drives and favourites, one
  click away, instead of a third thing next to the panes
- **Colours are chosen once for both themes.** Each one is made lighter or darker until it can
  be read on the background of the theme
- **Ignoring is only about what is seen.** Copying or deleting a folder still includes the
  files that lists leave out. Otherwise a moved folder would lose files without a word, or
  could not be deleted. The line below the list tells how many are left out

## Performance

Each ticket that touches lists measures with 100 000 files, before and after: the time until
the list is there, and that of one picture while scrolling, with all columns and with the
usual ones. With the usual ones nothing may get slower.

## Later versions

A rough order. Each one gets a plan of its own before it starts.

| Version | Contents |
|---------|----------|
| v2.1 | A command line below the panes, a terminal inside the window, one window for all starts |
| v2.2 | Trying again as administrator, keeping owners, copies that share their data on Btrfs and XFS, a log of operations, several queues, connecting network drives, servers as a virtual disk for all programs |
| v2.3 | Files for translations, more languages, packages as rpm and AppImage, ARM64 |
| v2.4 | More for searching and renaming, collecting files from many folders, more kinds of pictures, phones |

What was tried or looked up for them:

- **Terminal.** Windows has what a terminal inside another program needs only since version
  1809 of Windows 10. On older ones commands open a window of their own, as now. The library
  of Alacritty names these functions in a way that would keep the whole program from starting
  on Windows 7, so that only a library that understands the output can be used, and the rest
  is ours. A trial ran a shell that way on Linux, understood more than 20 MB of output per
  second, and got to know the folder of the shell, which the shell has to tell for that
- **Administrator.** Windows can do single operations with higher rights itself and asks the
  user for it, so no program of ours needs these rights there. Linux needs a small helper that
  belongs to root, so it will only be there with an installed package
- **Virtual disk.** Every program could open files on servers and in archives without a copy. On
  Linux that worked with FUSE in a trial for users without special rights, see
  [v1.9.6](../20270101_v1.9.6/spec.md#other-ways). On Windows it needs the driver of WinFsp, so it
  will only be there for those who have installed that. It reads with what plays films since 1.9.6.
  If the program is killed, the folder of the disk has to be cleared at the next start
- **ARM64.** All parts pass the compiler for Linux on ARM64 without a change. They have not
  run there yet. GitHub has such computers for the checks of public repositories

Not planned any more, with the reason:

- **macOS.** Nobody here can try it, and Apple wants a paid account for programs that open
  without a warning
- **Scripts in Lua.** The toolbar and *Open with* start any program with the names of the files
- **Plugins for contents, viewers and searches.** Each kind needs an interface that must stay
  the same for years. Nobody has asked for one yet
- **The search index of the system.** Each system has a different one, some have none, and what
  they find is often out of date

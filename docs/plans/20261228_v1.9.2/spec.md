# Ferro Commander v1.9.2: icons of the system

Lists can show the icons that the system has for files, and programs with their own ones, for
those who find files faster that way. The icons of this program stay the usual choice.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## Decisions

- **The icons of this program stay the default.** They look the same everywhere, are sharp in
  every size and need no time. The settings have the choice
- **Two kinds of icons, with different costs.** The icon of a type is asked for once per type
  and needs no file, so it is there for servers and archives as well. The icon in a file, as in
  programs, needs that file to be opened
- **Lists never wait.** All icons come from a thread in the background, and only for files that
  are visible. Until then, and if there is none, the icon of this program is shown in the same
  place, so that nothing moves
- **Files are only opened if that is cheap.** Files on servers, on network drives and those
  that are only in the cloud have the icon of their type
- **The answer for a type is kept while the program runs**, that for a file as long as its size
  and time stay the same. Neither is written to the disk: asking again is fast enough on a
  drive of this computer
- **One thread of its own, apart from thumbnails.** Icons can come from extensions of other
  programs, which may hang. Lists then keep the icons of this program, and nothing else stops

## Limits

- Programs on Linux have no icons in their files, so they have the one of their type
- Overlays of other programs, such as those for the state of a synchronised file, are not
  shown. Folders all have the same icon, also those with one of their own
- The toolbar and the lists of programs keep their icons

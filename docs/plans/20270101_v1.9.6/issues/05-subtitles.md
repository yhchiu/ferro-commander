# 05. Subtitles

A player finds `film.srt` next to `film.mp4` if both are files. At an address there is no folder
in which it could look.

- Files next to the film with the same name, or with one more part such as `film.zh-TW.srt`, get an
  address each: srt, ass, ssa, sub and vtt, and not more than eight
- Not those of pictures, which are two files, `film.idx` and `film.sub`. A player that has one of
  them looks for the other one next to it, which it cannot do at an address
- mpv gets them with `--sub-file`, which comes before `--` in the command line, and after the name
  of the app for those from Flatpak. VLC gets them with `:input-slave` after the film: unlike
  `--input-slave`, this also works if VLC is open already. Both were tried on Linux
- Other players get only the film. Each can be added once somebody has tried it
- The list of the pane has them already, so nothing has to be looked up. In the results of a
  search, these are only the subtitles that were found, too

Tests
- Unit: which files belong to a film, also with capitals, several languages, and a film whose name
  begins like that of another
- Unit: the command lines for mpv and VLC, installed and from Flatpak
- End to end: a film with two subtitles, one without, one in an archive, one in a list with the
  files of all subfolders, and a subtitle that somebody has changed

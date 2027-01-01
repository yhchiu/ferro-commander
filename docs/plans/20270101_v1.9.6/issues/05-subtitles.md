# 05. Subtitles

A player finds `film.srt` next to `film.mp4` if both are files. At an address there is no folder
in which it could look.

- Files next to the film with the same name, or with one more part such as `film.zh-TW.srt`, get an
  address each: srt, ass, ssa, sub, vtt and idx
- mpv gets them with `--sub-file`, VLC with `--input-slave`. Both were tried on Linux. The option
  comes before `--` in the command line, and after the name of the app for those from Flatpak
- Other players get only the film. Each can be added once somebody has tried it
- The list of the pane has them already, so nothing has to be looked up

Tests
- Unit: which files belong to a film, also with capitals, several languages, and a film whose name
  begins like that of another
- Unit: the command lines for mpv and VLC, installed and from Flatpak
- End to end: a film with two subtitles, one without, and one in an archive

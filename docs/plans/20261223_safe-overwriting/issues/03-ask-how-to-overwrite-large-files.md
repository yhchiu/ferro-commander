# 03. Ask how to overwrite large files

Copying a large file next to the old one costs a lot of space. For files above a
size from the settings, 100 MB at first, the user chooses between overwriting
safely, overwriting directly and skipping the file, for this one or for all in
this job. The dialog says what an interruption means for each. The question can
be turned off; a lack of space is always asked about.

Tests
- Unit: the limit from the settings, and settings files that do not know it yet
- Window: every choice, one choice for all, a file exactly at and one byte above
  the limit, and changing the setting
- Window: a server with too little space. The example plugin can have a size now

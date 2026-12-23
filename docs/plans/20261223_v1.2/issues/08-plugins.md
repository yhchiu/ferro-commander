# 08. Managing plugins

- The settings list all plugins with their versions. Each can be turned off, and those
  that the user has added can be removed. Everything takes effect at once; open
  connections go on until they are closed
- A plugin is installed from a file. It is copied into the folder of the user, gets its
  name from its manifest, and counts instead of one of the same kind that came with the
  program. An older one is replaced, also while it is in use
- Files are looked at before anything in them runs: whether they are libraries, complete,
  and made for this system and processor. Loading a file without its end can take the
  whole program down
- Whatever cannot be used is shown with the reason, also if it got into the folder in
  another way. For another version of the interface the reason names both versions and
  says which side is too old
- A new plugin is tried out under another name. If it is refused, the old one stays

Tests
- Headers of libraries for other systems and processors, and with missing ends
- The example plugin as a real library with changes to its file: cut in half, without its
  entry point, and with other versions of the interface
- In the window: installing, turning off, restarting and removing, and the reasons for
  five unusable files

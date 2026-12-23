# 01. Plugins open files as file systems

What archives need from the plugin interface. The decisions are in
[ADR 0006](../../../adr/0006-archives-as-file-systems.md).

- The manifest lists types of files with their endings, and what can be chosen for
  opening them or making new ones
- `open_file` is a new last member of the table of a plugin. It gets the file system
  that the file is in, which the plugin uses like the host uses those of the plugin
- `OpenedFile` in the host notices changes of the file, writes single changes at once,
  and gives jobs a view in which several changes take effect together
- Answers to questions are remembered while the file is open
- `NewFile` writes a file under a temporary name and puts it in its place at the end
- The example plugin keeps its memory in a file

Tests
- Tables of plugins for version 1.2 and before
- The common checks on the contents of a file, through the library of the example plugin
- A file in a file, changes together and one by one, two at the same time, a full drive,
  changes by others, a file that is there already, other contents, passwords

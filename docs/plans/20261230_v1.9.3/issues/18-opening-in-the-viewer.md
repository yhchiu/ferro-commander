# 18. Opening files in the viewer

Double clicks and Enter always open files with the program of the system. Looking at a file
needs F3.

- A new setting for programs: *Open files in the viewer if it can show them*. It is off at
  first
- It is for pictures, Markdown, source code and other texts. The name of a file decides, so
  nothing is read for that. All others open as before, and archives are still entered
- What opens is what F3 opens, also if the user has chosen another program for that. The
  neighbours can be reached with the arrow keys
- Some files should do something else than show their text, such as web pages and scripts. A
  field for exceptions has their patterns and can be changed. It begins with `*.htm; *.html;
  *.bat; *.cmd; *.js; *.vbs; *.reg; *.desktop` and others of these kinds
- While the setting is on, the menu of such files has *Open with the usual program* below
  *Open*. *Open with…* stays as it is

Tests
- Which names count: with and without an ending, upper case, exceptions, archives, pictures,
  unknown endings
- Settings of 1.9.2 can be read, and 1.9.2 can read the new ones
- End to end: double click and Enter on each kind, the usual program from the menu, a chosen
  viewer, files on a server and in an archive, links, the setting switched off

# 07. Editing favourites

*Edit…* in the menu of a favourite in the sidebar opens a form for its name and its folder.

- Without a name of its own it has the one of its folder, as now. The name of the user appears
  in the sidebar and in the list of a tab
- The folder is written as in the path of a pane. On a server, only the folder on that server
  can be changed. A connection as a favourite only has a name here, because its address belongs
  to the connection
- A folder that does not exist is allowed, since a drive may be away. The form says so. A
  folder that is a favourite already is not allowed twice
- The file of the settings stays readable for 1.9.1 and 1.9.2. They show the usual name

Tests
- Reading and writing with and without names, files of 1.9.0 and 1.9.2, and what 1.9.2 makes of
  the new ones
- What the form accepts: relative paths, folders that do not exist, the same one twice
- End to end: a new name, another folder, no name again, a folder on a server, a connection,
  and all of it after a restart

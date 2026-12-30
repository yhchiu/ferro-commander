# 08. One copy for other programs

A file on a server or in an archive is copied each time it is opened with another program.

- If the file has not changed since, neither there nor here, the copy that exists is opened again
- If the user has changed the copy and it was not uploaded yet, the program asks which one to open
- Copies are removed when the program ends, as now. If the room for temporary files gets short,
  the oldest that no program has open go first

Tests
- Opening the same file three times: one copy. After a change on the server: a new one
- Two files with the same name from different folders
- A copy that was changed, with and without uploading it

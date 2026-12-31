# 08. One copy for other programs

A file on a server or in an archive is copied each time it is opened with another program.

- If the file has not changed since, neither there nor here, the copy that exists is opened again
- If the user has changed the copy and it was not uploaded yet, the program asks which one to open
- Copies are removed when the program ends, as now. If the room for temporary files gets short,
  the oldest that no program has open go first

Done:
- Size and time tell whether the original is still the same. If a server only tells the minute,
  or no time at all, the file is copied each time as before
- Many programs read a file and close it, so that nobody can tell whether they still need it.
  So a copy stays for five minutes after it was opened, and as long as it has changes that are
  nowhere else. When it goes, its folder stays: a program that saves it later finds the folder,
  and the user is asked whether to upload it
- If the file is still on its way when the user opens it again, it is not fetched twice

Tests
- Opening the same file three times: one copy. After a change on the server: a new one
- Two files with the same name from different folders
- A copy that was changed, with and without uploading it

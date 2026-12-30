# 06. What Windows says about a file

On Windows, the hint also gets the owner, and the text that Explorer shows, such as the author
of a document or the length of a song. The text comes from `IQueryInfo`, which there has been
since Windows XP.

- A thread of its own asks, not the one for icons, and only for the hint that is open. The hint
  is there at once and grows when the answer comes. Whoever has moved on gets no answer
- A program that does not answer costs nothing but this text. As long as it hangs, hints only
  show what the list knows
- Not asked: servers, archives, network drives and files that are only online, because the
  answer needs the file to be opened
- Lines with the size or the time of the change are left out, because the hint has them. They
  are found by the names that Windows itself has for them, in its language
- What was learned is kept as long as the size and time of the file stay the same, for the last
  200 files
- The settings can turn it off. Then no file is opened for hints

Tests
- With a source for tests: an answer that comes late, none at all, an answer for another file,
  a changed file, the setting
- On the real Windows of the checks: a text file, a program with a version, a shortcut, a file
  that is gone. Afterwards the file can be deleted at once
- Which files are never asked about
- On Windows 7 as Wine has it: no text is no problem
- For the list of real computers: documents and songs on Windows 7 and 10

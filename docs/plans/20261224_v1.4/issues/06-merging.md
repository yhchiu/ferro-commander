# 06. Merging differences

- A difference is copied from one side to the other with the buttons between the texts or
  with Alt and an arrow key. All of them can be copied at once
- Every step can be undone and redone, also after the file was saved
- Each file is saved on its own, or both together. Its encoding, its line ends and its byte
  order mark stay as they were. The old contents survive if writing fails, as in the editor
- A file that cannot be written back exactly, because some of its bytes are no text, or that
  is where nothing can be written, stays as it is. Lines can still be copied from it
- The page asks before changes get lost. While there are some, the files are not read again,
  and neither the editor nor another encoding is offered

Tests
- Copying single differences and all of them, at both ends, and what is shown after it is the
  same as after a new comparison
- Undoing and redoing, also after case or spaces were ignored in between
- What is saved is known, even if the user goes on while the file is written
- Saving with CRLF and another encoding, leaving with and without saving, files that cannot
  be written back

# 09. Ask before synchronising fetches files

Comparing two folders by contents reads files that have the same size on both sides, which
fetches those that are only in the cloud. Copying such a file fetches it as well.

- Before the first file is read, the comparison says how many files and how much data that
  would be, like the features of [08](08-ask-before-fetching-contents.md). The user can go
  on, leave these files out, or stop
- Files that were left out are neither the same nor different, so nothing is done with
  them. They stay in the list, with the reason
- The last question before synchronising says how much of what is copied has to be fetched

Tests
- What is counted, on both sides, and what becomes of files that were left out
- How much a plan fetches
- Both questions in the window

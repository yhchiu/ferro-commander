# 22. Files that are in use for a moment on Samba servers

The tests with a real Samba server failed once while the computer was busy: a file
could not be overwritten right after reading it had been given up, because it was in
use (`STATUS_SHARING_VIOLATION`). The same could happen when a preview is closed and
the file is replaced.

The library sends the request to close before all later ones. It is likely that the
server waits for the reads that are still going on before it closes the file, and
answers the next request meanwhile. That was not observed directly.

- The plugin repeats a request that was refused for this reason, up to four times in
  about half a second. Nothing was done by such a request, so repeating it is safe
- After that, the refusal is reported as before

Tests, with the Samba server
- A file that another connection reads is reported as in use
- If that ends within the time, the file can be written

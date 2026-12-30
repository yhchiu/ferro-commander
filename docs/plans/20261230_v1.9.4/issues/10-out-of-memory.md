# 10. When there is no memory left

If the system has no memory left, the program ends at once. It cannot show anything in that
moment, but it can say so the next time.

- When a request for memory fails, a line with its size goes into a file that is already open.
  Nothing is written if the program goes on and ends as usual
- At the next start the program says that there was not enough memory, how much was wanted, and
  what it was doing: viewing a picture, changing a text, making an archive. Names of files are not
  in it, as in reports about errors
- If the system stopped the program itself, as Linux does, there is no line. Then the program only
  says that it ended unexpectedly, and that a lack of memory can be the reason
- Plugins have an allocator of their own and need the same layer

Tests
- With a limit for the memory: a picture, the editor, a 7z archive, a plugin. Each says at the next
  start what it was
- A failed request that was expected, and then a usual end: no message
- Killed: the general message. A usual end and shutting down the computer: none
- 20 million small requests are not measurably slower

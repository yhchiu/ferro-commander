# 04. Pauses and broken connections

Servers close connections that nobody uses, and networks fail for a moment. A player must not
notice, as it would take the end of a connection for the end of the film.

- If reading fails, the service opens the file again at the same place, three times within half a
  minute. The connection to the player stays open meanwhile
- If the file is another one by then, which its size and time tell, the connection ends, and a
  message says that the file has changed
- If it does not work, a message says so and names the server, with "Try again" and "Copy and open"
- Ending the program while somebody is reading asks first, like jobs that are not done. Somebody
  is reading as long as a connection is open. A player that has stopped does not count
- Disconnecting from the server does the same. Turning off its plugin does not matter, as
  connections that exist go on without it
- Nobody gets a message about a player that has already ended

Tests
- Integration: a server that closes the connection after a while, in the middle of a block, twice
  in a row, and for good; what arrives is the same as the file
- A file that changes between two parts
- End to end: ending the program while something plays and after it, disconnecting
- With real servers: the server starts again in the middle of a film

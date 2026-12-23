# 04. Reports about crashes

On Windows nobody sees why the program ended, as it has no console. Whenever it
panics, it now writes the version, the system, the time, the thread and the
place in the source to a file in the folder of the settings. The next start
tells where that is and can show it.

- The text of the error is only kept if it cannot contain names. The folder of
  whoever built the program is cut off
- A crash of OpenGL that makes the program start again without it is not reported
- Crashes in other libraries, such as graphics drivers, end the process without
  a panic and are not covered

Tests
- Unit: real panics with names of files and servers in their text; the size
- Window: a crash in a thread, the dialog at the next start, showing the report,
  and no dialog at the start after that

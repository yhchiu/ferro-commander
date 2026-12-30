# 08. An editor that does not need 450 times the size of the text

The text field lays out all lines of a text again and again, and keeps every character with its
place and its corners.

- Only the lines on the screen, with a few around them, are laid out. For the others the editor
  knows how many rows and characters they have
- After a change, only the lines that have changed are counted again
- Undoing keeps what was changed instead of the whole text each time
- All that works now stays: selecting, finding, replacing, going to a line, colours, zoom, input
  methods, line breaks at the edge of the window
- Programs that read the screen aloud get the lines on the screen. They get all lines now, but
  that takes the same memory once more

Tests
- For many texts and widths, rows and places are the same as with the usual layout: empty lines,
  long lines, tabs, Chinese, emoji, other line ends
- Undoing and redoing 1000 random changes
- The peak of the memory for 8 MB is below 200 MiB, and no picture takes longer than 50 ms after
  it was opened
- End to end: opening, typing at the start and the end, replacing all, saving. Pictures as before

# 07. Syntax colours

- The viewer, the quick view, the editor and the comparison of texts show programs and other
  formal texts in colours. The syntax is found by the name of the file, or else by the first
  line of the text. The user can choose another one, or none
- `syntect` reads the texts with regular expressions in pure Rust (`fancy-regex`), so there
  is nothing to build for old systems. `two-face` brings the descriptions of about 190
  languages that were collected for bat. All of them have permissive licenses, and their
  texts are in the packages
- There are ten kinds of words. Their colours belong to the light and the dark theme, so the
  themes that come with the descriptions are not needed

Speed
- Texts are read in the background, about 300 KB in a second. What is not known yet is shown
  without colours
- After a change only the lines from there on are read again, until the state is the same as
  before. It is remembered every 16 lines. Drawing waits up to 6 ms for the changed lines, so
  that they do not flicker
- Only the first 2 MB of a text get colours, and no lines with more than 4,000 bytes
- The editor lays out the text without colours, as before, and then only paints the rows
  around those that can be seen. With 8 MB this takes some milliseconds after a change and
  next to nothing otherwise

Tests
- Snapshots of small texts in 14 languages
- After random changes, also while the text is still being read, the colours are the same as
  after reading everything anew
- A long text has its first colours early, and typing at its start does not read all again
- The colours are what is drawn in the viewer, the editor and the comparison, also after
  typing, merging and choosing another syntax
- The license texts in the packages are those of the descriptions

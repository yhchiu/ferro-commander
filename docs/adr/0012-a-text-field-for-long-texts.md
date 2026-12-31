# 0012. The editor has a text field of its own

Status: accepted

## Context

The editor used the text field of egui. That one lays out the whole text, which keeps the place
and the four corners of every character, for all lines, whether somebody sees them or not. In
addition it copies the text several times for each picture, keeps up to 100 copies of it to undo
changes, and describes every line to programs that read the screen aloud. A text of 8 MB took
3.7 GB of memory and more than half a second for each picture. A 32-bit program cannot have that
much.

Options considered:

- **A lower limit for the size.** 8 MB is not much for a log file or a list, and even 1 MB took
  450 MB
- **Only another layout for the field of egui.** It takes a function for that, so rows that nobody
  sees could be blank. The copies of the text and what is told to screen readers would remain
- **Changing egui.** The project already carries one changed library, see
  [ADR 0001](0001-egui-with-software-fallback.md). A field like this is too special to be
  accepted there, so the changes would have to be made again for each new version

## Decision

`ui/editor/field.rs` is a text field that does the same as the one of egui, and is made for long
texts:

- **Rows without characters.** `Rows` knows for each row how many characters it has. All rows
  without anybody looking at them share a blank one of the same length. This is a normal `Galley`,
  so the functions of egui for moving the cursor, clicking and selecting work with it. Only the
  rows on the screen, some around them, and those next to the cursor are laid out for real
- **Counting instead of laying out.** Most lines are shorter than the window. The sum of the widths
  of their characters tells that. Other lines are laid out once to see where their rows end, and
  long ones in parts
- **Only what has changed is counted again**, from some rows before the change to the first row
  that begins where one began before
- **Changes are kept to undo them, not texts**, up to 48 MB. What is typed without a pause is one
  step, and so is everything that an input method does for a word
- **Words are looked for near the cursor.** The functions of egui look at the whole text
- **Screen readers get the lines on the screen**, and can select in them
- The place of the cursor stays where egui has it for its own fields, so the menu of the fields
  and everything else that looks for it there does not know the difference

## Consequences

- 8 MB take about 100 MB, and a picture some milliseconds. Opening and resizing the window need up
  to two seconds if the lines are very long, because all rows are counted then
- What egui adds to its field has to be added here as well. A test sends the same random keys,
  clicks and input methods to both fields and compares text, cursor and scroll position, so
  differences after an update of egui are noticed
- All rows have the same height, so there is one font for the whole text

# 04. Menus of text fields

A right click opens a menu with "Cut", "Copy", "Paste", "Delete", a line, and "Select all":

- In every field with one line: the path, the filter, names in the list, all dialogs and
  pages, the bars to look for words and to go to a line, and numbers in the settings
- In the text editor
- Passwords can be pasted, deleted and selected, but "Cut" and "Copy" are gray

Texts of the dialog for properties that can be selected get "Copy" and "Select all". They
are fields that can only be read now.

- One function does it for all fields, so that a new field gets the menu too
- Entries that would do nothing are gray, such as "Copy" when nothing is selected
- The entries do the same as the keys, so the editor can take them back
- A right click must not lose what is selected. egui moves the cursor with every button.
  Outside the selection, it moves the cursor first
- The menu must not end typing. The path and names in the list close when they lose the
  keyboard
- While the menu is open, Esc closes only the menu, and keys do nothing in the field
- Fields that are in a menu themselves work the same way

Lists of files, tabs and the comparison of texts keep the menus that they have.

Tests
- Each entry in a field and in the editor, also taken back. What is gray and when
- A selection that stays, inside and outside of it
- Path and names in the list while the menu is open, and after Esc
- Passwords: gray entries, and nothing in the clipboard with the keys either
- "Copy lines" in the comparison of texts works as before

# 05. Texts with very many lines

The viewer keeps 24 bytes for each line of a text of up to 32 MB. With empty lines, that is far
more than the text itself.

- Texts with more than a million lines are read in parts, like those over 32 MB
- For the others, the list of lines needs 4 bytes for each instead of 24

Tests
- 32 MB of empty lines, of short lines, and one single line: less than 200 MiB
- Finding, selecting, going to a line and changing the encoding on both sides of the limit

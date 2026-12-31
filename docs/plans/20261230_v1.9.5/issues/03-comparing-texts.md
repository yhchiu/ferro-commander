# 03. Comparing texts that are very different

- Lines that are the same at the start and the end are left out first. The rest is compared in
  parts of about 200 000 lines. Each part ends at a line that both sides have
- With only few different lines, such as a column of small numbers, the parts are ten times
  smaller. In the trial, the time grew with the square of their size: 100 000 of them took 10
  seconds at once, and 190 000 take 3 seconds in parts
- Between two parts, the comparison can be stopped: by closing the page, or with a button
- The page shows how far it is, and the differences found so far
- After 20 seconds, the rest is compared line by line, and the page says so

Tests
- For texts of less than one part, the result is the same as now
- The two texts of the trial are done in a few seconds. Texts without any common line, with one
  line, and with the same line a million times
- Closing the page ends the work. Putting the differences together again always gives both texts

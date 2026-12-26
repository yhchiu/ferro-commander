# 02. Fewer missing characters

- Today one sample each for ten writing systems decides which fonts of the computer fill in.
  Take samples for all writing systems that Windows or Debian have fonts for, and for rare
  Chinese characters, characters of Hong Kong, box drawing, mathematics and newer emojis
- Fonts with a fixed width are ignored today. Use them if no other font has the character
- Chinese, Japanese and Korean share code points and draw them differently. The language of
  the system decides which font comes first, then the order there is now
- Stays in the background, and stops as before once every sample is found
- The database of fonts is kept for ticket 06, which needs it too

Tests
- For every sample: if any font of the computer has it, one of ours or of those that fill in
  has it, too
- The order for Taiwan, Hong Kong, China, Japan and Korea, with made-up lists of families
- In the package tests on Debian: a folder with names in many writing systems, looked at in
  a picture

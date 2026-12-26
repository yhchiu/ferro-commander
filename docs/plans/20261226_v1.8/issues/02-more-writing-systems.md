# 02. Fewer missing characters

- Today one sample each for ten writing systems decides which fonts of the computer fill in.
  Take samples for all writing systems that Windows or Debian have fonts for, and for rare
  Chinese characters, characters of Hong Kong, box drawing, mathematics and newer emojis
- Fonts with a fixed width are ignored today. Use them if no other font has the character
- A font that has only a picture in color for a character is no help, because it would be
  shown as nothing
- Several files can hold fonts of the same name. Today the last one takes the place of the
  others, and their characters are missing
- Chinese, Japanese and Korean share code points and draw them differently. The language of
  the system decides which font comes first, then the order there is now. Whoever chose
  Chinese for the program gets the characters of Taiwan
- Stays in the background, and stops as before once every sample is found

Tests
- For every sample: if any font of the computer has it, one of ours or of those that fill in
  has it, too
- The order for Taiwan, Hong Kong, China, Japan and Korea, with made-up lists of families
- No two fonts with the same name in the table
- By hand: the real program shows a folder with names in about 40 writing systems

# 06. Markdown in the viewer

- Files that end with `.md` or `.markdown` open as a document. The text is one click or the
  key 1 away, the document has the key 4. The quick view shows documents too
- Headings, emphasis, lists, tasks, quotes, code with colors, tables, lines and links.
  Tags of HTML are left out, and the text between them stays
- Links to the web and to mail addresses open in the browser. The address is shown below the
  mouse. Links to a heading go there. Nothing else can be opened from a document
- Pictures show their description only. Nothing is loaded from the network, so nobody
  learns that a file was opened
- Up to 2 MB, the same limit as for colors. Longer files open as text
- Selecting, copying and the menu work like in [05](05-selecting-text-in-the-viewer.md),
  and what is copied is what can be read

`pulldown-cmark` reads the files (MIT, a parser only). `egui_commonmark` would draw them as
well, but brings a style, pictures and selections of its own that do not fit to the rest.

Tests
- What each part becomes, broken files, deep nesting, tags, dangerous addresses
- In the window: going between document and text, links, headings, words that are looked
  for, a large file, both themes

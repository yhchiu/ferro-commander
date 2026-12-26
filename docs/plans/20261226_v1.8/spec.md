# Ferro Commander v1.8: fonts and zoom

The user chooses the font of the interface and the font of texts, and makes texts larger or
smaller without changing the interface. Comes before v1.9.

One file per ticket in [`issues/`](issues). Each ticket is one commit-sized task and names
the tests it needs.

## What there is, and what is missing

As of 1.7.1.

| Wish | Today | Ticket |
|------|-------|--------|
| A font for the interface | Missing. It is Inter, in three weights | [06](issues/06-choosing-fonts.md) |
| A font for the viewer | Missing. It is Hack | [06](issues/06-choosing-fonts.md) |
| Size of the interface | There as a zoom from 75 % to 200 %, in the settings and with Ctrl and `+`, `-`, `0`. The keys use other steps than the settings | [07](issues/07-zoom-of-the-interface.md) |
| Size of texts in the viewer | Missing. Only pictures can be zoomed | [04](issues/04-zoom-of-texts.md), [05](issues/05-zoom-of-editor-and-comparison.md) |
| No missing characters | Partly. Fonts of the computer fill in, but only for ten samples. Telugu, Khmer, Burmese, Tibetan and others stay boxes, even if a font has them | [02](issues/02-more-writing-systems.md) |
| Fast with all of this | Mostly. Without OpenGL, a large screen full of different characters is slow already | [03](issues/03-room-for-characters.md) |

## Decisions

- **Zoom instead of sizes in points.** The interface has about 150 fixed sizes of text and
  46 fixed heights. If only the text grew, it would be cut off in rows and buttons. A zoom
  makes everything larger together. Texts get a zoom of their own, so that a long text can
  be large while the lists stay as they are
- **Steps.** Both zooms go through a list of steps, never in between. Every step can be
  tested, and glyphs are only drawn for these sizes
- **A chosen font comes first, never alone.** What it does not have comes from our fonts and
  then from those of the computer. So no choice leads to boxes that were not there before
- **Icons come before any font.** They have code points of the private use area, and other
  fonts use the same ones: 310 of them in Inter as it is installed on many computers, all
  1513 in one of the Unifont files
- **Two fonts.** One for the interface, and one with a fixed width for texts, bytes, the
  editor and the comparison. Columns of bytes and marks of differences rely on the fixed
  width. Markdown uses the font of the interface, and that for texts in code

## Performance

Measured on 2026-12-26 with four cores and without OpenGL, which is the slower case. Two of
three lines were Chinese.

| | Result |
|---|---|
| Larger text, up to 78 points | No slower. Scrolling took 7 to 9 ms per frame at 1920 × 1080 for each size |
| Change of a font or a zoom | One frame of 25 to 35 ms, at 3840 × 2160 about 100 ms, since all glyphs are drawn anew |
| Finding fonts, 175 faces | 4 to 6 ms, in the background as today |
| Measuring which families have a fixed width | 8 ms |
| More fonts to fill in | No difference |
| 3840 × 2160 at 200 %, only different characters | 50 to 190 ms to lay out every frame, even if nothing moves: the glyphs do not fit into 2048 × 2048 pixels. With 4096 × 4096 pixels, less than 1 ms if nothing moves |

What follows from this:

- Nothing more happens before the first frame than opening the files of the chosen fonts
- The list of fonts is made when the page of the settings opens, not at the start
- The names in this list are not shown in their own fonts. That would load all of them

## Limits

- The library that lays out texts does not join or reorder characters. Arabic, Hebrew,
  Hindi, Khmer, Burmese and similar writing systems are readable at best. A font does not
  change that
- Fonts that consist only of pictures of characters, such as `.fon`, and PostScript fonts of
  type 1 cannot be used
- Emojis have one color

## Not in v1.8

- Colors that can be chosen (v2.0)
- A font for each part of the window, as Double Commander has them. Two cover what differs
- Sizes in points

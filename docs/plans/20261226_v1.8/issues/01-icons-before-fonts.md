# 01. Icons stay icons, whatever font is chosen

- The icons are characters of the private use area. Our Inter has none there, because we
  removed them. Nobody can do that with a font that the user chooses
- The font of the icons becomes the first one of every family of the interface. For that it
  must not have letters: it has 30 other characters, among them a to z. Make a copy without
  them, as for Inter, and describe how in `assets/fonts/README.md`
- The first font also gives the height of the lines. The copy gets that of Inter, so lines
  stay as high as they are for every font
- The family with a fixed width gets no icons at all, since what is in a file is not ours.
  Fonts for programmers often have characters of their own there
- `theme::fonts` takes the chosen fonts and puts them after the icons and before ours

Tests
- The copy has every icon of the original, and nothing else
- With a font in front that has the same code points, icons and letters still come from the
  right fonts
- Lines are as high with every font

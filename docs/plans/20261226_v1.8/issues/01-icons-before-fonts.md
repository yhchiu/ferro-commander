# 01. Icons stay icons, whatever font is chosen

- The icons are characters of the private use area. Our Inter has none there, because we
  removed them. Nobody can do that with a font that the user chooses
- The font of the icons becomes the first one of every family. For that it must not have
  letters: today it has 30 other characters, among them a to z. Make copies without them, as
  for Inter, and describe how in `assets/fonts/README.md`
- `theme::fonts` takes the chosen fonts and puts them after the icons and before ours

Tests
- The first font of each family has every icon that the program uses, and no letter
- With a font in front that has the same code points, icons and letters still come from the
  right fonts

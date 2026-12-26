Inter by The Inter Project Authors, version 4, under the SIL Open Font License
(`Inter-LICENSE.txt`).

The characters of the private use area were removed, because they hide the icons
of Phosphor, and glyphs without a character of their own were dropped with them:

    pyftsubset Inter-Regular.ttf --unicodes="U+0000-DFFF,U+F900-FFFF" \
        --layout-features=kern,mark,mkmk,ccmp,locl --no-hinting

Phosphor Icons, version 2.1, under the MIT license (`Phosphor-LICENSE.txt`). It is
the same file that the crate `egui-phosphor` 0.12 has.

The icons come before every other font, whatever the user chooses. So the letters
were removed, and the lines are as high as those of Inter. The icons stay in the
middle of the line, where they were before:

    pyftsubset Phosphor.ttf --unicodes="U+E000-F8FF" --layout-features= \
        --no-hinting --output-file=Icons-Regular.ttf

Then set the ascender to 1067 and the descender to -172 in `hhea` and `OS/2`, of
1024 units per em, and the gap between lines to 0.

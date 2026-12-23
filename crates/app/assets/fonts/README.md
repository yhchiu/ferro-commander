Inter by The Inter Project Authors, version 4, under the SIL Open Font License
(`Inter-LICENSE.txt`).

The characters of the private use area were removed, because they hide the icons
of Phosphor, and glyphs without a character of their own were dropped with them:

    pyftsubset Inter-Regular.ttf --unicodes="U+0000-DFFF,U+F900-FFFF" \
        --layout-features=kern,mark,mkmk,ccmp,locl --no-hinting

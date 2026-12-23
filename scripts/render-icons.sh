#!/bin/sh
# Makes the icons in all sizes from the drawing. Needs rsvg-convert and
# ImageMagick. The results are kept in the repository.
set -eu
cd "$(dirname "$0")/../packaging/icons"

for size in 16 24 32 48 64 128 256; do
    rsvg-convert --width $size --height $size --output $size.png ferro-commander.svg
done
convert 16.png 24.png 32.png 48.png 64.png 256.png ferro-commander.ico

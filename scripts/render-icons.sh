#!/bin/sh
# Makes the icons in all sizes and the picture of the installer from drawings. Needs
# rsvg-convert and ImageMagick. The results are kept in the repository.
set -eu
cd "$(dirname "$0")/../packaging/icons"

for size in 16 24 32 48 64 128 256; do
    rsvg-convert --width $size --height $size --output $size.png ferro-commander.svg
done
convert 16.png 24.png 32.png 48.png 64.png 256.png ferro-commander.ico

# Twice as large as it is on a screen without scaling.
cd ../windows
rsvg-convert --width 328 --height 628 side.svg | convert - -colors 128 -type palette BMP3:side.bmp

#!/bin/sh
# Builds the Debian package in `dist`. Meant to run in the container that
# scripts/build-deb.sh starts, but any Debian system with Rust will do.
set -eu
cd "$(dirname "$0")/../.."

: "${CARGO_TARGET_DIR:=target/debian}"
export CARGO_TARGET_DIR
cargo build --release --locked \
    -p ferro-commander -p ferro-plugin-archive -p ferro-plugin-ftp -p ferro-plugin-nfs \
    -p ferro-plugin-rclone -p ferro-plugin-s3 -p ferro-plugin-sftp -p ferro-plugin-smb \
    -p ferro-plugin-webdav

root=$CARGO_TARGET_DIR/package
rm -rf "$root"
install -D -m 755 "$CARGO_TARGET_DIR/release/ferrocmd" "$root/usr/bin/ferrocmd"
for plugin in archive ftp nfs rclone s3 sftp smb webdav; do
    install -D -m 644 "$CARGO_TARGET_DIR/release/libferro_plugin_$plugin.so" \
        "$root/usr/lib/ferro-commander/plugins/libferro_plugin_$plugin.so"
done
install -D -m 644 packaging/linux/ferro-commander.desktop \
    "$root/usr/share/applications/ferro-commander.desktop"
icons=$root/usr/share/icons/hicolor
for size in 16 24 32 48 64 128 256; do
    install -D -m 644 "packaging/icons/$size.png" \
        "$icons/${size}x$size/apps/ferro-commander.png"
done
install -D -m 644 packaging/icons/ferro-commander.svg \
    "$icons/scalable/apps/ferro-commander.svg"
install -D -m 644 packaging/debian/copyright \
    "$root/usr/share/doc/ferro-commander/copyright"
scripts/third-party-licenses.py "$(rustc --print host-tuple)" | gzip -9 -n \
    > "$root/usr/share/doc/ferro-commander/THIRD-PARTY.txt.gz"

# Finds the packages with the C library and the like, and their versions. The
# others in `control` are loaded while the program runs.
work=$CARGO_TARGET_DIR/shlibs
mkdir -p "$work/debian"
printf 'Source: ferro-commander\n\nPackage: ferro-commander\nArchitecture: any\n' \
    > "$work/debian/control"
files=$(find "$(realpath "$root")" -name ferrocmd -o -name '*.so')
depends=$(cd "$work" && dpkg-shlibdeps -O $files | sed 's/^shlibs:Depends=//')

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
arch=$(dpkg --print-architecture)
size=$(du --summarize --apparent-size --block-size=1024 "$root" | cut -f 1)
mkdir -p "$root/DEBIAN" dist
sed "s/@VERSION@/$version/; s/@ARCH@/$arch/; s/@SIZE@/$size/; s/@DEPENDS@/$depends/" \
    packaging/debian/control > "$root/DEBIAN/control"
fakeroot dpkg-deb --build "$root" "dist/ferro-commander_${version}_$arch.deb"

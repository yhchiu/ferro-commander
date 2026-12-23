#!/bin/sh
# Builds the archive for Windows 7 and later in `dist`, on Linux.
#
# Usage: build-windows.sh [x86_64|i686]
#
# Needs MinGW-w64, curl, unzip, zip, Python with pefile, and the source code of
# the standard library (`rustup component add rust-src`). See ADR 0002.
set -eu
cd "$(dirname "$0")/.."

arch=${1:-x86_64}
target=$arch-win7-windows-gnu
mingw=$arch-w64-mingw32
build=target/win7
mkdir -p "$build" dist

# Libraries describe Windows 8 and later, where a few functions of ole32.dll
# moved to combase.dll, which Windows 7 does not have. This import library
# leads back to ole32.dll, which has them on every version.
shim=$PWD/$build/$arch-shim
mkdir -p "$shim"
functions='CoCreateFreeThreadedMarshaler CoTaskMemAlloc CoTaskMemFree'
{
    echo 'LIBRARY ole32.dll'
    echo EXPORTS
    printf '%s\n' $functions
} > "$shim/ole32.def"
# Rust uses the plain names on 32-bit systems too.
$mingw-dlltool --no-leading-underscore \
    --input-def "$shim/ole32.def" --output-lib "$shim/libole32shim.a"
# Asking for them right away makes the linker take them from here.
wanted=$(printf ',-u,__imp_%s' $functions)

# The win7 targets have no compiled standard library, and building it needs an
# option that stable compilers only accept with RUSTC_BOOTSTRAP.
name=$(echo "$target" | tr - _)
export RUSTC_BOOTSTRAP=1
export "CC_$name=$mingw-gcc" "AR_$name=$mingw-ar"
flags="--cfg=windows_slim_errors -Zpre-link-args=-Wl$wanted -Zpre-link-args=$shim/libole32shim.a"
export "CARGO_TARGET_$(echo "$name" | tr '[:lower:]' '[:upper:]')_RUSTFLAGS=$flags"
export "CARGO_TARGET_$(echo "$name" | tr '[:lower:]' '[:upper:]')_LINKER=$mingw-gcc"
cargo build --release --locked --target "$target" --target-dir "$build" \
    -Zbuild-std=std,panic_unwind \
    -p ferro-commander -p ferro-plugin-archive -p ferro-plugin-ftp -p ferro-plugin-nfs \
    -p ferro-plugin-sftp -p ferro-plugin-smb -p ferro-plugin-webdav

# What Microsoft says about the first Windows version of each function.
version=71.0.60-preview
sum=4ed9996a959a819b6e81b86f6a394319aec0cc4d0e54c216daef12e95694c712
package=$build/win32metadata-$version.nupkg
if [ ! -e "$package" ]; then
    id=microsoft.windows.sdk.win32metadata
    curl --fail --silent --show-error --location --output "$package.new" \
        "https://api.nuget.org/v3-flatcontainer/$id/$version/$id.$version.nupkg"
    mv "$package.new" "$package"
fi
echo "$sum  $package" | sha256sum --check --quiet
unzip -o -q "$package" Windows.Win32.winmd -d "$build"

number=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
folder=ferro-commander-$number-windows-$arch
files=$build/$folder
rm -rf "$files"
mkdir -p "$files/plugins"
release=$build/$target/release
cp "$release/ferrocmd.exe" LICENSE "$files"
cp README.md "$files/README.txt"
scripts/third-party-licenses.py "$target" > "$files/THIRD-PARTY.txt"
for plugin in archive ftp nfs sftp smb webdav; do
    cp "$release/ferro_plugin_$plugin.dll" "$files/plugins"
done
python3 scripts/check_win7_imports.py "$build/Windows.Win32.winmd" \
    "$files/ferrocmd.exe" "$files"/plugins/*.dll

archive=$PWD/dist/$folder.zip
rm -f "$archive"
(cd "$build" && zip -q -r -9 "$archive" "$folder")
echo "$archive"

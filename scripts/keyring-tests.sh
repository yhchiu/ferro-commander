#!/bin/sh
# Tests how passwords are kept, with a keyring of its own that is gone
# afterwards. Needs dbus-run-session and gnome-keyring-daemon.
set -eu
cd "$(dirname "$0")/.."

: "${CARGO_HOME:=$HOME/.cargo}" "${RUSTUP_HOME:=$HOME/.rustup}"
export CARGO_HOME RUSTUP_HOME
folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
export HOME="$folder/home" XDG_RUNTIME_DIR="$folder/run"
export XDG_DATA_HOME="$HOME/.local/share"
mkdir -p "$XDG_DATA_HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"

dbus-run-session -- sh -c '
    # The password of the keyring, which is empty here, comes from the input.
    printf "\n" | gnome-keyring-daemon --unlock --components=secrets >/dev/null
    cargo test --package ferro-commander --lib passwords_are_kept -- --ignored
'

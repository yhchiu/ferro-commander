#!/bin/sh
# Tests how the desktop portal is asked for programs, with a message bus of its own.
# Needs dbus-run-session.
set -eu
cd "$(dirname "$0")/.."
exec dbus-run-session -- cargo test --package ferro-commander --lib \
    the_portal_is_asked_for_programs -- --ignored

#!/bin/sh
# Drags files between the program and another one, on X11 and on Wayland, with screens of
# their own. Needs Xvfb and xdotool for the first, sway for the second, and Python with GTK 3
# for the other program. grim and ImageMagick are only needed for pictures.
#
# Usage: drag-tests.sh x11|wayland [FOLDER FOR PICTURES]
set -eu
system=$1
pictures=$(realpath "${2:-/nonexistent}")
cd "$(dirname "$0")/.."
cargo build --quiet --workspace
program=$PWD/target/debug/ferrocmd
helpers=$PWD/scripts/drag-tests
python=${PYTHON:-python3}

work=$(realpath "$(mktemp -d)")
pids=
trap 'kill $pids 2>/dev/null || true; rm -rf "$work"' EXIT
mkdir "$work/from" "$work/from/sub" "$work/to" "$work/config" "$work/run"
mkdir -p "$work/other/my projects"
chmod 700 "$work/run"
export XDG_RUNTIME_DIR="$work/run" LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1 FERRO_LOG=info
echo dragged > "$work/from/ä b.txt"
echo given > "$work/other/given.txt"
echo '{"sidebar": false, "window": {"size": [620, 500]}}' > "$work/config/settings.json"

if [ "$system" = x11 ]; then
    unset WAYLAND_DISPLAY
    export GDK_BACKEND=x11
    Xvfb -displayfd 3 -screen 0 1280x800x24 3> "$work/display" 2> /dev/null &
    pids="$pids $!"
    while [ ! -s "$work/display" ]; do sleep 0.1; done
    DISPLAY=:$(cat "$work/display")
    export DISPLAY
    point() {
        for step; do
            case $step in
                down) xdotool mousedown 1 ;;
                up) xdotool mouseup 1 ;;
                *,*) xdotool mousemove "${step%,*}" "${step#*,}"; sleep 0.05 ;;
                *) sleep "$step" ;;
            esac
        done
    }
    arrange() {
        for _ in $(seq 100); do
            window=$(xdotool search --onlyvisible --name "^$1\$" | tail -1)
            [ -n "$window" ] && break
            sleep 0.1
        done
        [ -n "$window" ] || { echo "there is no window $1"; exit 1; }
        xdotool windowmove "$window" "$2" 0
    }
    photograph() {
        [ ! -d "$pictures" ] || import -window root "$pictures/drag-$system-$1.png"
    }
else
    unset DISPLAY
    export GDK_BACKEND=wayland WLR_BACKENDS=headless WLR_RENDERER=pixman
    export WLR_LIBINPUT_NO_DEVICES=1
    cat > "$work/sway" <<END
output HEADLESS-1 mode 1280x800
default_border none
default_floating_border none
for_window [app_id="ferro-commander"] floating enable, resize set 620 500, move position 0 0
for_window [title="^other"] floating enable, resize set 600 500, move position 640 0
exec sh -c 'echo \$SWAYSOCK > $work/socket; echo \$WAYLAND_DISPLAY > $work/display'
END
    sway --config "$work/sway" 2> "$work/sway.log" &
    pids="$pids $!"
    for _ in $(seq 100); do [ -s "$work/display" ] && break; sleep 0.1; done
    [ -s "$work/display" ] || { cat "$work/sway.log"; exit 1; }
    WAYLAND_DISPLAY=$(cat "$work/display")
    SWAYSOCK=$(cat "$work/socket")
    export WAYLAND_DISPLAY SWAYSOCK
    point() {
        "$python" "$helpers/pointer.py" 1280 800 "$@"
    }
    arrange() {
        sleep 3
    }
    photograph() {
        [ ! -d "$pictures" ] || grim "$pictures/drag-$system-$1.png"
    }
fi

fail() {
    echo "$1"
    photograph failed
    cat "$work/program.log"
    exit 1
}
expect() {
    for _ in $(seq 40); do
        grep -qxF "$1" "$work/log" 2>/dev/null && return
        sleep 0.1
    done
    fail "the other program did not get “$1”: $(cat "$work/log" 2>/dev/null)"
}

"$program" --config "$work/config" "$work/from" "$work/to" 2> "$work/program.log" &
program_id=$!
pids="$pids $program_id"
arrange 'Ferro Commander' 0
"$python" "$helpers/other.py" other-taker "$work/log" &
taker=$!
pids="$pids $taker"
arrange other-taker 640
sleep 1
photograph start

# To the other program: the second file, after a folder.
list="file://$work/from/%C3%A4%20b.txt"
point 70,217 0.3 down 0.3 80,225 110,240 300,300 600,300 660,300 700,300 720,310 0.5
photograph dragging
point up 0.5
expect "copy $list"

# Out of the window, back into it, and into the folder. A dialog asks, whose button is at
# the end of the way.
: > "$work/log"
point 70,217 0.3 down 0.3 80,225 110,240 600,300 660,300 700,300 600,300 300,250 110,200 70,190 0.5
photograph back
point up 1
photograph returned
[ ! -s "$work/log" ] || fail "the other program got something: $(cat "$work/log")"
point 540,340 541,346 0.2 down up 1
[ "$(cat "$work/from/sub/ä b.txt")" = dragged ] || fail 'the file was not copied into the folder'
[ -e "$work/from/ä b.txt" ] || fail 'the file is gone'

# From the other program: a file into the pane that is not the active one.
give() {
    "$python" "$helpers/other.py" "other-$1" "$work/log" "$2" &
    giver=$!
    pids="$pids $giver"
    arrange "other-$1" 640
    sleep 1
}
kill "$taker"
give giver "$work/other/given.txt"
point 900,250 0.3 down 0.3 890,250 860,255 700,260 600,260 470,260 460,265 0.5
photograph receiving
point up 1
photograph received
point 540,340 541,346 0.2 down up 1
[ "$(cat "$work/to/given.txt")" = given ] || fail 'the file of the other program did not arrive'

# A folder onto the toolbar.
kill "$giver"
give folder "$work/other/my projects"
point 900,250 0.3 down 0.3 890,250 860,255 700,100 600,30 450,25 400,22 0.5
photograph button
point up 2
photograph buttons
grep -q 'my projects' "$work/config/settings.json" || fail 'there is no button for the folder'

# Closing the window ends everything that dragging needs.
if [ "$system" = wayland ]; then
    swaymsg --quiet '[app_id="ferro-commander"] kill'
    wait "$program_id" || fail 'the program did not end well'
fi
# Tests have no other services.
if grep -v UDisks2 "$work/program.log" | grep -i 'panic\|warn\|error'; then
    fail 'there are complaints'
fi
echo "Dragging works on $system."

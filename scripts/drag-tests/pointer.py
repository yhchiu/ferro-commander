#!/usr/bin/env python3
"""Moves the pointer on a Wayland desktop made with wlroots, and presses its button.

Usage: pointer.py WIDTH HEIGHT COMMAND...
A command is X,Y or down or up or a number of seconds to wait."""
import os
import socket
import struct
import sys
import time

BUTTON_LEFT = 0x110

desktop = socket.socket(socket.AF_UNIX)
name = os.environ.get("WAYLAND_DISPLAY", "wayland-0")
desktop.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], name))


def text(value):
    data = value.encode() + b"\0"
    return struct.pack("I", len(data)) + data + b"\0" * (-len(data) % 4)


def send(target, request, data=b""):
    size = 8 + len(data)
    desktop.sendall(struct.pack("II", target, size << 16 | request) + data)


def numbers(*values):
    return struct.pack(f"{len(values)}I", *values)


def read_exactly(count):
    data = b""
    while len(data) < count:
        more = desktop.recv(count - len(data))
        if not more:
            sys.exit("the desktop has closed the connection")
        data += more
    return data


def events():
    while True:
        target, head = struct.unpack("II", read_exactly(8))
        yield target, head & 0xFFFF, read_exactly((head >> 16) - 8)


DISPLAY, REGISTRY, DONE, MANAGER, POINTER, FLUSHED = 1, 2, 3, 4, 5, 6
send(DISPLAY, 1, numbers(REGISTRY))
send(DISPLAY, 0, numbers(DONE))
incoming = events()
for target, event, data in incoming:
    if target == REGISTRY and event == 0:
        number, length = struct.unpack("II", data[:8])
        interface = data[8 : 8 + length - 1].decode()
        if interface == "zwlr_virtual_pointer_manager_v1":
            send(REGISTRY, 0, numbers(number) + text(interface) + numbers(1, MANAGER))
            send(MANAGER, 0, numbers(0, POINTER))
            break
    elif target == DONE:
        sys.exit("this desktop has no pointers that programs can move")

width, height = map(int, sys.argv[1:3])
for command in sys.argv[3:]:
    now = int(time.monotonic() * 1000) & 0xFFFFFFFF
    if command in ("down", "up"):
        send(POINTER, 2, numbers(now, BUTTON_LEFT, int(command == "down")))
    elif "," in command:
        x, y = map(int, command.split(","))
        send(POINTER, 1, numbers(now, x, y, width, height))
    else:
        time.sleep(float(command))
        continue
    send(POINTER, 4)
    time.sleep(0.05)
send(DISPLAY, 0, numbers(FLUSHED))
for target, event, data in incoming:
    if target == FLUSHED:
        break
    if target == DISPLAY and event == 0:
        sys.exit(f"the desktop complains: {data}")

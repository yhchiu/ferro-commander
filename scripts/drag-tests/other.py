#!/usr/bin/env python3
"""Another program that takes files and gives them, made with GTK as many others.

Usage: other.py TITLE LOG [FILE]
Writes what is dropped on the window to LOG. FILE can be dragged from the window."""
import pathlib
import sys

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gtk  # noqa: E402

title, log = sys.argv[1:3]
given = sys.argv[3:]

window = Gtk.Window(title=title)
window.set_default_size(600, 500)
label = Gtk.EventBox()
label.add(Gtk.Label(label="other program"))
window.add(label)


def received(_widget, context, _x, _y, data, _info, time):
    with open(log, "a", encoding="utf-8") as file:
        action = context.get_selected_action().value_nicks
        file.write(f"{','.join(action)} {' '.join(data.get_uris())}\n")
    context.finish(True, False, time)


def wanted(_widget, _context, data, _info, _time):
    data.set_uris([pathlib.Path(name).absolute().as_uri() for name in given])


actions = Gdk.DragAction.COPY | Gdk.DragAction.MOVE
if given:
    label.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, [], Gdk.DragAction.COPY)
    label.drag_source_add_uri_targets()
    label.connect("drag-data-get", wanted)
else:
    label.drag_dest_set(Gtk.DestDefaults.ALL, [], actions)
    label.drag_dest_add_uri_targets()
    label.connect("drag-data-received", received)
window.connect("destroy", Gtk.main_quit)
window.show_all()
Gtk.main()

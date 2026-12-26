# 0001. Use egui, with a software-rendering fallback

Status: accepted

## Context

The user interface must look modern, handle folders with very many entries, be
driven entirely from the keyboard, and start on machines as old as Windows 7 and
Debian 10. Those machines often have no usable GPU driver: a Windows 7 virtual
machine exposes only OpenGL 1.1, and remote desktops hide the GPU.

Options considered:

- **Slint** has a software renderer and a GPL license. Its text stack finds
  fallback fonts through `IDWriteFactory2`, which Windows 7 does not have, so
  mixed Latin and Chinese text would lose glyphs there.
- **iced** has a software renderer. Its table widget lays out every row, so a
  virtualised file list would have to be written from scratch as well.
- **egui** draws everything itself, loads fonts from memory, and needs nothing
  from the operating system beyond a window. It has no software renderer of its
  own; `egui_software_backend` provides one.

## Decision

Use egui. Render through OpenGL (`glow`) and, if that cannot be initialised,
restart the process with the software renderer. `--renderer gl|software` forces
a choice. A restart is required because winit allows one event loop per process.

## Consequences

- The egui version is pinned to the one `egui_software_backend` supports.
- The application code is renderer-agnostic: one `ui` method is called by both.
  `egui_software_backend` also brings the event loop of its window. It ended the
  program without a question, so a changed copy of it is in `third-party`. The
  alternative was an event loop of our own, which would be more code to maintain
  than this change.
- Dragging files out to other programs is not available, since winit lacks it.

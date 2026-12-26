# Changed libraries

Libraries that Ferro Commander has to change are here, and `Cargo.toml` uses them instead of
the ones on crates.io.

## egui_software_backend

Version 0.0.3 from crates.io, commit `0df1a177abe795b5973d89db2b5901fc2c672dae` of
<https://github.com/DGriffin91/egui_software_backend>, under the MIT license or the Apache
license 2.0. Examples, tests, pictures and what belongs to them in `Cargo.toml` are left out.

Changed in `src/winit.rs`:

- If the user or the program closes the window, the program gets a frame that says so, and
  can answer with `ViewportCommand::CancelClose`, as with `eframe`. Without the change, the
  window closes at once
- Textures can have 4096 pixels on each side, and `MAX_TEXTURE_SIDE` says so. Without the
  change it is the 2048 of egui, which is too small for a large screen full of different
  Chinese characters

If a new version of the library does the same, this copy can go.

For a new version of egui, put the new source here and apply the change again. The history of
`src/winit.rs` shows it.

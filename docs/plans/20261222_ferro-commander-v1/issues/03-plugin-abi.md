# 03. Plugin ABI, SDK and host

C ABI, manifest, `export_plugin!`, loader, and a `Vfs` implementation that
forwards to a loaded plugin.

Tests
- Integration: build an in-memory plugin as a real shared library, load it, and
  run the full `Vfs` surface through the ABI, including errors and panics

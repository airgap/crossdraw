# Crossdraw on Wayland

Build from this directory with Rust 1.91 or newer, pkg-config, xkbcommon development files and an authorized Gravitas checkout at revision `94b4b5e4927dc044160e5b33d02d5cf003193483`. Its `shell/ui` and `shell/xdg` directories must be present. The launcher resolves the local Gravitas crate through Cargo’s patch setting. Keep Cargo.lock for the toolkit's pinned dependency versions.

```sh
export GRAVITAS_ROOT=/path/to/lykos-d
./linux-cargo test --locked
./linux-cargo run --locked
./linux-cargo run --locked -- /absolute/path/to/Drawing.crow
```

The app starts with a white 1024 × 768 page. Draw with a pointer or a pressure-sensitive pen on a compositor offering Wayland tablet v2. Toggle Eraser or press E to erase whole strokes. Press B to return to the brush. The eraser tip on a compatible tablet temporarily erases even with the brush selected. Escape cancels a stroke. Ctrl+Z undoes it. Ctrl+Y or Ctrl+Shift+Z redoes it.

Open and Save Copy require a desktop file chooser portal and a compositor supporting Wayland window export (zxdg_exporter_v2). Ctrl+O opens a drawing. If there are unsaved edits, choose Save Copy, press Escape to keep editing, or choose Discard & Open. Cancelling the chooser or selecting an unreadable project keeps the current drawing and its history.

Ctrl+S opens Save Copy. Choose a new filename ending in .crow. The app refuses to replace an existing file and verifies that the saved bytes and reopened drawing match. The shared engine reads its supported single-page ink subset of uncompressed .crow v3, up to 16 MiB.

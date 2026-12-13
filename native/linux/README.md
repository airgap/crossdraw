# Crossdraw on Wayland

Build from this directory with Rust 1.91 or newer, pkg-config, xkbcommon development files and an authorized Gravitas checkout at revision `94b4b5e4927dc044160e5b33d02d5cf003193483`. Its `shell/ui` and `shell/xdg` directories must be present. The launcher resolves the local Gravitas crate through Cargo’s patch setting. Keep Cargo.lock for the toolkit's pinned dependency versions.

```sh
export GRAVITAS_ROOT=/path/to/lykos-d
./linux-cargo test --locked
./linux-cargo run --locked
./linux-cargo run --locked -- /absolute/path/to/Drawing.crow
```

The app starts with a white 1024 × 768 page. Draw with a pointer or a pressure-sensitive pen on a compositor offering Wayland tablet v2. Toggle Eraser or press E to erase whole strokes. Press B to return to the brush. The eraser tip on a compatible tablet temporarily erases even with the brush selected. Escape cancels a stroke. Ctrl+Z undoes it. Ctrl+Y or Ctrl+Shift+Z redoes it.

Choose Layers or press L to show the stack. Each stroke has its own layer, numbered from the bottom. New strokes appear at the top. Click a row or use Up and Down to select it. Home and End jump to the top and bottom. With the list focused, press Space to hide or show the stroke, Ctrl+Up or Ctrl+Down to reorder it, or Delete to remove it. Layer changes support undo, redo and crash recovery. Hidden layers stay in the project and are omitted from PNG and SVG exports. Press L again to return to the canvas.

Open and Save Copy require a desktop file chooser portal and a compositor supporting Wayland window export (zxdg_exporter_v2). Ctrl+O opens a drawing. If there are unsaved edits, choose Save Copy, press Escape to keep editing, or choose Discard & Open. Cancelling the chooser or selecting an unreadable project keeps the current drawing and its history.

Ctrl+S opens Save Copy. Choose a new filename ending in .crow. The app refuses to replace an existing file and verifies that the saved bytes and reopened drawing match. The shared engine reads its supported single-page ink subset of uncompressed .crow v3, up to 16 MiB.

Enter a six-digit RGB color in Ink, with or without the leading #. The swatch previews it. Set the brush diameter from 1 to 64 px with the slider or [ and ]. Changes apply to new ink. Export PNG (Ctrl+Shift+P) writes a raster image. Export SVG (Ctrl+Shift+V) writes vector outlines. Both use a white background and require a new filename. Exports keep unsaved work and undo history intact.

## Recovery

One editor session at a time owns the draft in `$XDG_STATE_HOME/app.crossdraw.inkpreview`, normally `~/.local/state/app.crossdraw.inkpreview`. Completed edits, undo and redo update the draft. A stroke still in progress can be lost on a crash. If a recovery update fails, save a copy immediately.

If a draft is unreadable, keep the directory shown in the error window for inspection. Move that directory aside while the preview is closed to start a separate session.

On restart a recovered draft opens as unsaved, with its history. If a file manager also supplied a project, Open requested lets you load it after saving or explicitly discarding the recovered edits. A verified project save or confirmed discard clears the draft. Cancelling an Open or a failed load preserves it.

## Staging desktop integration

These commands build a private test prefix. They leave the desktop's existing defaults alone. The MIME type is `application/x-crossdraw`. The preview can only open the ink subset described above.

```sh
export CARGO_TARGET_DIR="$(mktemp -d)"
./linux-cargo build --locked
prefix="$(mktemp -d)"
id=app.crossdraw.inkpreview
install -Dm755 "$CARGO_TARGET_DIR/debug/crossdraw-linux" "$prefix/bin/crossdraw-linux"
install -Dm644 "desktop/$id.desktop" "$prefix/share/applications/$id.desktop"
install -Dm644 "desktop/$id.svg" "$prefix/share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 "desktop/$id.xml" "$prefix/share/mime/packages/$id.xml"
desktop-file-validate "$prefix/share/applications/$id.desktop"
XDG_DATA_DIRS="$prefix/share" update-mime-database "$prefix/share/mime"
update-desktop-database "$prefix/share/applications"
HOME="$prefix" XDG_DATA_HOME="$prefix/share" XDG_DATA_DIRS="$prefix/share" PATH="$prefix/bin:$PATH" gio mime application/x-crossdraw
```

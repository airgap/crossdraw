# Crossdraw on Wayland

Build from this directory with Rust 1.91 or newer, pkg-config, xkbcommon development files and an authorized Gravitas checkout at revision `94b4b5e4927dc044160e5b33d02d5cf003193483`. Its `shell/ui` and `shell/xdg` directories must be present. The launcher resolves the local Gravitas crate through Cargo’s patch setting. Keep Cargo.lock for the toolkit's pinned dependency versions.

```sh
export GRAVITAS_ROOT=/path/to/lykos-d
./linux-cargo test --locked
./linux-cargo run --locked
./linux-cargo run --locked -- /absolute/path/to/Drawing.crow
```

The app starts with a white 1024 × 768 page. Draw with a pointer or a pressure-sensitive pen on a compositor offering Wayland tablet v2. Escape cancels a stroke. Ctrl+Z undoes it. Ctrl+Y or Ctrl+Shift+Z redoes it.

Ctrl+S opens Save Copy through the desktop file chooser portal. Choose a new filename. The app refuses to replace an existing file. Pass a saved copy to the launcher to reopen it. The shared engine reads its supported single-page ink subset of the .crow v3 format.

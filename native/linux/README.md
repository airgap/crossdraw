# Crossdraw on Wayland

Build from this directory with Rust 1.91 or newer, pkg-config, xkbcommon development files and an authorized Gravitas checkout at revision `94b4b5e4927dc044160e5b33d02d5cf003193483`. Its `shell/ui` and `shell/xdg` directories must be present. The launcher resolves the local Gravitas crate through Cargo’s patch setting. Keep Cargo.lock for the toolkit's pinned dependency versions.

```sh
export GRAVITAS_ROOT=/path/to/lykos-d
./linux-cargo test --locked
./linux-cargo run --locked
./linux-cargo run --locked -- /absolute/path/to/Drawing.crow
```

Crossdraw shows its Linux controls, keyboard hints and accessibility labels in English or Spanish. It checks `LC_ALL`, `LC_MESSAGES` and `LANG` in that order. A colon-separated `LANGUAGE` list can select a supported language unless the locale is `C` or `POSIX`. To try Spanish for one launch, run `LC_ALL=es_MX.UTF-8 LANGUAGE=es ./linux-cargo run --locked`. Some engine and operating system errors keep their original wording. Artwork text, layer names and shortcuts stay as entered.

Gravitas supplies the interface colors and motion settings. Changing the desktop skin updates the controls and the area around the page. The paper and artwork colors stay the same. Escape dismisses an open menu and returns focus to its button. Tab and Shift+Tab continue from there.

The app starts with a white 1024 × 768 page. Draw with a pointer or a pressure-sensitive pen on a compositor offering Wayland tablet v2. The canvas shows a brush ring on hover. When the pen reports tilt, a dot inside the ring points toward the top of the pen. Pressure controls the stroke. A custom paint tip can also use tilt to increase the brush diameter. On systems that suppress mouse emulation when an application handles tablet events, use a mouse or keyboard for the controls.

Enter a six-digit RGB color in Ink, with or without the leading #. The swatch previews it. Set the brush diameter from 1 to 64 px with the slider or [ and ]. E or the eraser tip erases whole strokes in vector mode and pixels on a paint layer. Press B to return to the brush. Escape cancels a stroke. Ctrl+Z undoes an edit. Ctrl+Y or Ctrl+Shift+Z redoes it.

Use the wheel to zoom around the pointer, or Ctrl++ and Ctrl+− to zoom around the center, up to 16× the fit scale. On a Wayland compositor with pointer gestures, pinch with two fingers on the touchpad to zoom and slide them together during the pinch to pan. Drag with the middle button to pan. Ctrl+0 fits the page. A recovered draft restores its zoom, position and Layers panel when the document ID and dimensions match. Opening a file starts at fit.

Choose Tools → Hand and zoom or press H. Enter a percentage of the fitted page size from 100% to 1600% and press Enter, or choose a preset. When zoomed in, drag the page with the left mouse button, pen or eraser tip. With the canvas focused, use arrow keys to pan. Escape cancels a drag. Press H, Done or Escape when idle to resume drawing. Zoom to selection (Ctrl+Shift+0 or Ctrl+Shift+1) fits the active area or polygon in the respective selection tools. Otherwise it fits the selected layer. A paint layer spans the whole page.

In Tools → Workspace choose the side of the Layers panel and move the toolbars to the top or bottom. Rail off cycles through left, right and off. The thumb rail adjusts brush size and zoom and fits the page. Each choice is saved to workspace.json beside the recovery files. Reset layout replaces that file with the defaults. Done or Escape returns to the canvas.

On a paint layer, choose Wet mix to blend the current ink color with paint under the brush. Set wetness, paint load, mix ratio, flow and hardness from 0 to 100%. Spacing is measured in brush diameters, above 0 through 2. Choose Apply mix to start painting. W selects the wet mixer with its current settings. The wet mixer uses the current diameter and respects Lock alpha. Pressure and tilt have no effect. Save a named preset to reuse the mix.

On a paint layer, choose Brush tip to try pressure curves, smoothing, tilt and texture. The classic brush stays active until you choose Apply tip. Spacing is a fraction of the brush diameter, above 0 through 2. Smoothing ranges from 0 to 90%. Tilt boost and texture depth range from 0 to 100%. Texture scale runs from 10% to 1000%. Choose No texture to use the other settings alone. Custom tip reopens these settings. Choose Classic brush to turn them off or Escape to cancel. Erasers use the classic tip. These settings affect new paint strokes only. Opening a project starts with the classic brush. Save a brush preset to reuse the tip after restart.

Choose Tools → Presets & shortcuts to name and save up to 12 brushes. A preset includes the ink color, size, eraser, paint or vector mode, fill or smudge, alpha lock, softness and opacity. A smudge preset preserves your current ink color. Choose a saved name to apply it. Paint presets require a visible paint layer. Enter an existing name to replace or remove a preset. Extra undo and redo keys accept a letter or Shift plus a letter, such as K and Shift+K. Use Ctrl with those keys. Blank fields remove assignments. Apply keys saves them without changing the built-in history keys. Settings are stored in brushes.json beside the recovery files. If that file cannot be read, Back up and reset preserves it before restoring defaults.

In the image, curve and layer editors, Save copy & close or Ctrl+S writes a new file and returns to the drawing. Session history ends when the editor closes. Split copy and Save panel copy keep the editor open.

Choose Edit copy → Refresh linked PNGs… and select an uncompressed .crow v3 project. The preview uses the PNG pixels cached in the project. Use Page Up or Page Down to select a link. Then choose Refresh PNG or Ctrl+O to select a file with the exact name and dimensions shown. The editor never opens a stored path or keeps a grant. It refreshes the pixel cache and file digest together. Undo and Redo follow refresh order across images, up to 24 steps or 32 MiB. Ctrl+S saves a separate copy. These temporary edits have no crash recovery.

Choose Edit copy → Replace embedded PNGs… and select an uncompressed .crow v3 project. The preview shows the source pixels for each eligible unlocked image on a static sRGB board. Filters, warps and other layers stay in the project. Use Page Up or Page Down to switch images. Choose Replace PNG or press Ctrl+O for a static, same-size 8-bit sRGB PNG without a profile or orientation tags. Undo and Redo apply to the selected image. Ctrl+S saves all replacements together to a new .crow file. Neither the original project nor your open drawing changes. These temporary edits have no crash recovery. Escape asks before discarding changes.

Choose Tools → Shapes. Drag between the two corners or type their coordinates, then select Line, Rectangle, Ellipse or Curve to add a full-pressure vector outline. The curve runs from the first to the second corner. Its C1 and C2 handles appear in gold. Choose Done to return to drawing.

Choose Edit copy → Edit curve in copy… to edit one cubic segment of an unlocked, static vector path in an uncompressed .crow v3 project. The preview shows the isolated curve in layer coordinates, with a fixed start, two round controls and a square end anchor. Page Up and Page Down browse segments before editing. Drag a point, or use 1, 2 or 3 to select it and the arrow keys to nudge by one unit (Shift for ten). Type X and Y and press Enter or Apply for precise placement. Escape cancels a drag or resets pending coordinates.

Snap applies to drags. Typed coordinates stay exact. Choose pixels, a 10 px grid, artboard guides, or artboard edges and center. Grid lines thin out at small scales. Arrows always move by exact increments. Snapping requires a supported layer placement. Ctrl+Z and Ctrl+Y undo and redo curve edits. Ctrl+S saves a new project and returns to the drawing. Split copy writes a separate copy with the current segment divided at its midpoint and keeps the editing session open. The editor refuses unsafe splits, including some styled curves. The source and active drawing stay untouched. Unsaved curve edits have no crash recovery.

Choose Edit copy → Edit layers in copy… to change visibility, position, opacity and blend mode on static boards in an uncompressed .crow v3 file. Previous layer and Next layer follow the board order from bottom to top, with groups before their children. Enter a layer number and press Go to jump. Locked or ambiguous targets are omitted. A hidden parent still hides its children. The controls show each layer’s own settings.

Nudge moves the layer by one unit in the parent’s coordinates, before any parent rotation or scaling. Tab to a Nudge button, then press an arrow for one unit or Shift+arrow for ten. Holding a key moves once. Moving a group leaves its children’s local X and Y unchanged. Undo restores the previous position. Auto-layout children and layers without usable coordinates cannot be moved. Whole-unit steps preserve existing fractional offsets. Raster and embedded image layers need whole-pixel positions including parent offsets for native PNG and PDF proofs.

Save panel copy adds a comic panel with an empty Lettering layer to the selected layer’s board in a new file. The copy includes the applied layer edits. The current layer editor and its history stay open and unchanged. Return to the drawing and choose Edit copy → Edit lettering in copy… to add text to the new file.

Enter an opacity from 0 to 100 and press Enter or Apply opacity. Escape resets pending input. Only layers with a stored opacity in range support this setting. Choose Normal, Multiply, Screen, Darken or Lighten under Blend. A missing or unsupported mode stays unchanged. Ctrl+Z and Ctrl+Y return to the affected layer. Ctrl+S saves a new copy. This view has no canvas preview or crash recovery. Your active drawing and its draft stay separate.

Choose Tools → Polygon lasso or press Shift+L on a visible paint layer. Click corners or enter Vertex X and Y and choose Add point. The outline closes automatically after three points. Backspace on the canvas removes the last point. Clear resets the polygon. Ctrl+C copies the enclosed pixels as a transparent PNG. Turn off Lock alpha in the lasso panel to cut. Ctrl+X waits for the exact PNG bytes before clearing the pixels. If a clipboard manager rewrites the PNG or you cancel with Esc, the pixels stay in place. The clipboard may already contain a copy. Move lasso shifts the pixels and outline by whole pixels using ΔX and ΔY. Undo and Redo restore both while the lasso stays open. Esc or Done exits. Save Copy keeps your pixel edits. The temporary outline is discarded when you leave the tool.

Choose Tools → Select area. Drag or enter two opposite corners in whole canvas pixels. Copy area and Ctrl+C copy this region of the selected layer as a transparent PNG. Clear area removes pixels from a visible paint layer. Move area shifts those pixels by ΔX and ΔY and composites them over the destination. The box stays fixed when moving pixels. Flip horizontal and Flip vertical mirror the selection. Use 90° left or 90° right to turn the pixels and swap the box dimensions while keeping its top-left corner fixed. The entire destination must fit the page. Copy to layer selects a new full-size paint layer with transparent pixels outside the box. These edits require a visible paint layer. While Select area stays open, Undo and Redo also restore the box and layer for each area edit. Tools also contains Rename layer and Duplicate layer, which places a copy immediately above the original.

Choose Layers or press L to show the stack, numbered from the bottom. New vector strokes appear at the top with color swatches. Paint layers have a checkerboard icon. Click a row or use Up and Down to select it. Home and End jump to the top and bottom. With the list focused, press Space to hide or show a layer, Ctrl+Up or Ctrl+Down to reorder it, or Delete to remove it. Press L again to return to the canvas.

Choose + Paint or press Ctrl+Shift+N to add a transparent layer. P selects a visible paint layer. Adjust softness, opacity and Lock alpha to recolor existing pixels. Flood fill (G) uses connected pixels on the selected paint layer. Fill visible uses the combined image to find boundaries and writes only to the selected paint layer. Tolerance 0 matches the starting color exactly. Tolerance 24 and 64 compare alpha and each color channel weighted by alpha against the starting pixel. Gap closes horizontal or vertical breaks up to 1, 2 or 4 pixels. Reduce it for narrow areas. Expand grows the fill into the boundary by up to 1, 2 or 4 pixels. Both default to 0. Fill visible includes white paper when all three settings are zero. Any positive setting makes it sample a transparent background so white ink and empty paper stay distinct. Fill presets remember all three settings. Smudge (M) drags existing paint with pen pressure. Web smudge (Shift+M) uses constant strength and a spacing of one quarter of the brush diameter, matching the web editor. Both work on a visible paint layer and support Strength, Softness and Size. Saved presets remember which smudge tool you chose. Lock alpha preserves transparency. Brush (B) resumes painting. Choose Vector ink or press V for new vector strokes.

Choose Style in Layers to edit opacity and blend mode. Apply style commits both in one edit. Transform shifts a layer in pixels, rotates clockwise in degrees or scales by a percentage about the page center. Off-page raster pixels are cropped. Apply ink changes the selected vector stroke to the current color and size. Choose Points to inspect the selected vector stroke. Hover over a sample, then click to select it or drag it with a pointer or pen. The dotted lines preview its new connections. Release to keep the new position and the original pressure as one edit. Escape or a focus change cancels the drag. Zoom or pan with the middle button to separate nearby samples. Use Prev and Next to navigate, edit X, Y and pressure (0 to 1), then choose Move, Insert or Remove. Choose Done to resume drawing.

Copy PNG or Ctrl+C puts the visible artwork on the Wayland clipboard with transparency. Paste or Ctrl+V adds an image/png offer as a new editable paint layer at the top left. Use a static 8-bit sRGB PNG without an embedded profile, up to 16 MiB, that fits on the page and within the raster budget. Escape cancels a waiting paste. In text fields Ctrl+C and Ctrl+V operate on text. A clipboard manager may be needed to keep an offer after the app closes.

Choose FX to apply Invert, Desaturate, Threshold, Posterize, Brightness / contrast, Vibrance +50%, Exposure (±1 EV), Shadows / highlights or Photo filter to the selected layer. Vibrance boosts muted colors. Exposure raises or lowers brightness by one stop. In Shadows / highlights, enter a number from -100 to 100 for each percentage. Positive amounts lift shadows and darken highlights. Photo filter takes a six-digit hex color and a density from 0 to 100. Turn off Preserve luminosity to blend without correcting luminosity. Add effect appends one adjustment. Clear effects removes the stack. Each layer holds up to four adjustments. Save a .crow copy to retain them. PSD export renders the adjustments into each pixel layer.

In FX, choose Channel mixer. The RGB mixer has one row per output channel. Each row gives the contributions of red, green and blue, in that order. A weight of 1 keeps the full input. The gray mixer sends a single weighted sum to all three channels. Black and white adjusts six hues from −200% to 300%. Choose Add effect to append a mixer. To change an existing RGB or gray mix in place, choose its effect number in the mixer menu and use Update mixer. Escape returns to FX without applying the fields.

## Frames

Create the layers first. In Frames, enter a duration in milliseconds and choose Capture to append the current layer visibility and opacity. Edit visibility or opacity, then capture again. Capture shares artwork with the current frame. Changes to the underlying pixels, points and effects apply to every frame sharing the drawing. New layers use their own visibility and opacity on these frames.

Choose Copy frame to insert an independent copy after the current frame and return to drawing. In Preview, Copy frame copies the displayed frame. Edit frame opens that frame’s source drawing, so edits affect every frame that shares it. Check the status bar for the active frame and sharing. Preview applies captured visibility and opacity. The editor shows the underlying layers while drawing. Each copy has independent ink and paint layers. All paint layers across the project share an 8 MiB pixel budget. For example, one 1024 × 768 paint layer uses 3 MiB per independent drawing. A third independent drawing would exceed the limit, so the app leaves the project unchanged.

Choose Manage to change the active frame. Set time accepts milliseconds from 0 through 600000. Zero uses the timeline’s frame rate. Recapture replaces the frame’s stored visibility and opacity with the current layer settings. Earlier and Later move the active frame and its timing together. Delete frame asks before removing that frame and any artwork used only by it. Keep at least one frame or choose Clear frames to remove the timeline. Press Escape to leave Manage or dismiss a confirmation.

For two or more frames, choose Play to watch from the first frame. Playback follows the saved durations, uses the frame rate for unspecified durations and repeats when looping is enabled. Stop leaves the displayed frame open for inspection. Escape returns to drawing. Playback changes no artwork or history.

Preview steps through the frames without editing the project. Back to artwork returns to the live layer settings. Escape exits Preview and resumes drawing on the active artwork. Clear frames keeps the active artwork and removes the animation and other drawings. Undo restores the timeline and its drawings. Save Copy keeps the timeline in .crow. Export GIF in Frames writes the animation on white paper. Capture accepts 20 to 600000 ms. GIF rounds to the nearest 10 ms and requires each rounded duration to be at least 20 ms. Export APNG writes an animated .png on white paper. Set whole milliseconds or use zero for a whole-number frame rate. Durations over 65535 ms must fit in two 16-bit integers as a reduced fraction of a second. Playback speed depends on the viewer. Timeline PDF writes one page per frame, in order, with captured visibility and opacity. The toolbar’s Export menu writes the ordinary artwork even during a frame preview. Timeline exports leave the editable project and recovery draft intact.

## Lettering copies

Choose Edit copy → Edit lettering in copy… to open an uncompressed v3 .crow file alongside your drawing. Prev and Next show the board and layer names. Select an editable layer and change its text. Undo text and Redo text, Ctrl+Z and Ctrl+Y affect only this session. Undo changes before switching layers. Esc moves from the text field to the controls. Choose Save Copy… or Ctrl+S and pick a new filename ending in .crow.

Each copy changes one text layer. Existing styles and artwork stay in the file. Open the copy in the web editor to preview typography. Locked layers, layers with individual character styles or transforms and boards with animation cels are excluded. The active drawing and its recovery draft stay intact. Unsaved lettering has no crash recovery.

## Vector mask copies

Choose Edit copy → Edit mask in copy… and select an uncompressed v3 .crow file. Previous mask and Next mask move between existing vector masks on unlocked groups and vector layers on static boards. Check the board and layer names, then choose Enable mask or Disable mask. Ctrl+Z and Ctrl+Y undo and redo mask changes. Return the mask to its original state to switch layers.

Save Copy… or Ctrl+S writes one change to a new .crow file. Open the copy in the web editor to preview the result. Esc returns to the drawing or asks you to confirm Discard & Return. The open drawing, recovery draft and original file stay intact. Unsaved mask changes have no crash recovery.

## Files and export

Open, Save Copy and Export use the desktop file chooser portal. On compositors with Wayland window export (zxdg_exporter_v2), the dialog is attached to the editor. On others, including Weston 15, look for a separate chooser window. Finish or cancel it before resuming edits. Ctrl+O opens a drawing. If there are unsaved edits, choose Save Copy, press Escape to keep editing, or choose Discard & Open. Cancelling the chooser or selecting an unreadable project keeps the current drawing and its history.

Ctrl+S opens Save Copy. Choose a new filename ending in .crow. The app refuses to replace an existing file and verifies that the saved bytes and reopened drawing match. The engine reads single-page uncompressed .crow v3 projects containing supported vector and paint layers. It can also import a subset of 8-bit RGB PSD files with ordinary pixel layers. Masks, groups and unsupported layer properties cause an error. Files are limited to 16 MiB and the decoded raster stack to 8 MiB. Each 1024 × 768 paint layer uses 3 MiB.

Export writes a new file and leaves the draft and history intact. PNG (Ctrl+Shift+P), JPEG and GIF use white paper. Transparent PNG, WebP and TIFF preserve alpha. SVG (Ctrl+Shift+V) and PDF combine vector outlines and embedded raster layers over white. PSD preserves hidden layers, converts vector strokes to pixels and rounds opacity to 8 bits. Its decoded layer budget includes converted strokes. Save a .crow copy to retain editable vector points.

## Recovery

One editor session at a time owns the draft in `$XDG_STATE_HOME/app.crossdraw.inkpreview`, normally `~/.local/state/app.crossdraw.inkpreview`. Completed edits, undo and redo update the draft. A stroke still in progress can be lost on a crash. If a recovery update fails, save a copy immediately.

If a draft is unreadable, keep the directory shown in the error window for inspection. Move that directory aside while the preview is closed to start a separate session.

On restart a recovered draft opens as unsaved, with its history. If a file manager also supplied a project, Open requested lets you load it after saving or explicitly discarding the recovered edits. A verified project save or confirmed discard clears the draft. Cancelling an Open or a failed load preserves it.

## Checking x86-64 runtime compatibility

A build linked on a recent system may require newer math symbols than a target runtime provides. In our Linux check the host build needed GLIBC_2.43 for `acosf` and `atan2f`. Linking to the Freedesktop Platform 25.08 math library lowered the highest glibc import to GLIBC_2.39. Other build environments can produce different requirements.

After fetching the locked dependencies, use the installed runtime directories for your machine. These examples use system-wide Flatpak paths. The temporary link selects a library at build time. Keep the runtime libraries out of the application archive.

```sh
set -eu
runtimes=/var/lib/flatpak/runtime/org.freedesktop.Platform/x86_64
old="$runtimes/25.08/active/files/lib/x86_64-linux-gnu"
linkdir="$(mktemp -d)"
test -r "$old/libm.so.6"
ln -s "$old/libm.so.6" "$linkdir/libm.so"
./linux-cargo rustc --bin crossdraw-linux --release --locked --offline -- -L "native=$linkdir"
binary="${CARGO_TARGET_DIR:-target}/release/crossdraw-linux"
readelf --version-info "$binary"
for version in 25.08 26.08; do
    lib="$runtimes/$version/active/files/lib/x86_64-linux-gnu"
    "$lib/ld-linux-x86-64.so.2" --library-path "$lib" --list "$binary"
done
```

The loader lists resolved libraries. Check the actual editor separately in an isolated Wayland session with a file chooser portal. Remove `--list` from the loader command to launch the editor with that runtime. Verify clipboard copy, cut, Undo, Redo and Save Copy, then reopen the saved file. Use a separate private state directory for each session. These checks cover the runtime libraries and leave Flatpak packaging and hardware graphics testing separate.

The pinned Gravitas checkout carries a proprietary license. Keep builds private unless the copyright holder has authorized redistribution. Check third-party notices separately.

## Staging desktop integration

These commands build a private test prefix. They leave the desktop's existing defaults alone. The MIME type is `application/x-crossdraw`. File manager registration applies to .crow files.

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

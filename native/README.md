# Crossdraw native ink preview

The three apps use the same Rust drawing and history code. Each opens a white 1024 × 768 page. Use Ctrl+Z to undo, Ctrl+Y or Ctrl+Shift+Z to redo, and Ctrl+S to save. Undo during contact cancels the current stroke. Save a project before leaving. Each app also keeps a private recovery draft for unexpected exits.

Select Eraser to remove whole strokes, or press E on desktop. B returns to the brush. A single eraser gesture can remove several paths. Undo restores their order, geometry and pressure together. A missed or cancelled gesture keeps the Redo branch available.

Choose a six-digit RGB color and a diameter from 1 to 64 pixels. Settings apply to the next stroke. On desktop use [ and ] for size, Ctrl+Shift+P for PNG and Ctrl+Shift+V for SVG. PNG exports the current opaque page. SVG exports pressure outlines on white. Both leave the drawing editable and unsaved.

Open Layers to inspect strokes from top to bottom. Every vector stroke gets its own layer above the others. Selection targets visibility, reordering and deletion. A hidden layer stays editable in the project and the eraser leaves it alone. PNG and SVG omit hidden strokes. A project save preserves layer IDs, order, names, visibility, geometry and style. Reopening reconstructs Undo from the saved strokes, including hidden ones. Older previews may refuse a colored file. Keep the newer build and an independent project copy. Antialiased edges can look darker than in the first preview.

Drafts containing both raster data and independent cels, including in Undo or Redo, use CROWDR08. Earlier previews refuse to open those recovery directories. Other drafts use CROWDR07. This build reads versions 01 through 08. New vector strokes mark `stroke.inkCoverage` as `single` so repeated samples cannot darken their edges. Strokes without that field retain their original coverage even beside new ink. Keep your pre-upgrade files and draft directory separate. Previews predating single coverage refuse projects with the new field and cannot recover CROWDR07. To return to an earlier build, open a pre-upgrade copy in its own profile. Reinstall this build to resume newer edits.

The private draft records completed edits, including erased strokes, the current brush and both history stacks. On restart the newest valid checkpoint opens as unsaved work. The app can recover the prior checkpoint if the newest is damaged. Work in progress or edits since the last successful checkpoint can be lost. Each recovery directory supports one writer. Keep any unreadable drafts for inspection. An explicit discard or verified project save can retire the draft. Image export does not clear it.

Add a paint layer for pressure brushes, soft edges, pixel erasing and connected fill. Paint under ink by moving the paint layer lower in the stack. Layer opacity and Normal, Multiply, Screen, Darken and Lighten apply to the entire layer. Transforming a paint layer resamples it and clips pixels outside the page. Undo restores the previous pixels. Vector layers retain editable pressure points.

Use Smudge on a visible paint layer to drag its existing colors. Brush pressure changes the contact area. Opacity controls mixing strength and Lock alpha preserves each pixel’s transparency. The selected ink color has no effect on Smudge. A tap leaves the image unchanged.

On a visible paint layer, select a rectangle to flip it horizontally or vertically, turn it 90° in either direction or copy the region to its own layer. A turn keeps the top left fixed and swaps width and height. Paint extending past the original rectangle covers nearby pixels according to its alpha. Turns that extend beyond the canvas are refused. A copy keeps the original adjustments and blend mode and uses a full canvas of the raster budget. Each change takes one Undo step.

Fill follows four connected neighbors on a paint layer. Fill Visible samples all visible layers. With tolerance, gap and expansion at zero the visible reference includes white paper. Changing any of them selects a transparent reference, so white outlines on clear pixels can stop the fill. Gap closes small breaks before filling and expansion extends the result under the outline. All three hosts expose both controls.

The polygon lasso accepts 3 to 2,048 on-canvas vertices. A pixel belongs to the selection when its center is inside the polygon by the even-odd rule. Cut and move edit raster layers. The engine can also copy vector ink. Linux and Windows use the system clipboard. Android keeps the selection in this document session and pastes onto a new full-size layer at the original coordinates. Reopening clears the Android selection.

The engine and WASM support editable RGB channel mixers. Pass nine row-major weights to `Ink.add_channel_matrix` or three weights to `Ink.add_channel_gray`. The stored layer keeps its source pixels and the ordered adjustments participate in history.

Insert a static 8-bit PNG to place a paint layer at the upper left. The editor rejects clipping and embedded profiles or orientation metadata. Android uses its document picker. On Linux use Ctrl+C for the composite and Ctrl+V to paste PNG. On Windows paste PNG with Ctrl+V or place a file with Ctrl+Shift+O.

Stack up to four adjustments per layer. Invert, Desaturate, Threshold, Posterize, Brightness/Contrast, Vibrance +50% and Exposure ±1 EV leave the source intact in the project. Clear the stack to see the original. Undo and Redo restore the stack. Image copies include the adjusted colors.

Try the [animation fixture](fixtures/animation.crow). The first frame holds for 120 ms and the second for 230 ms. Prepare all layers, capture a frame, change layer visibility or opacity, then capture again. Frames sharing a drawing also share its stacking order and effects. New layers appear in those frames according to their current settings. Removing a layer removes its artwork from all frames that share that drawing.

Capture accepts 20 to 600,000 ms. GIF export rounds to 10 ms and uses white paper. Animated PNG exports each rendered frame with its exact delay and loop setting. A delay that cannot fit the APNG fraction fails before export. Android providers may report a generic MIME type for .apng files. The timeline allows 512 frames and 8,192 overrides. Each capture uses two overrides per layer. Undo retains at most 2 MiB of timeline data. GIF export caps the total area at 268,435,456 pixels.

Timeline PDF exports each frame as a separate page in playback order, including the captured visibility and opacity. The ordinary PDF command exports the current source drawing. Each page uses the project resolution or 72 dpi when unspecified.

Use transparent PNG, lossless WebP or TIFF to keep alpha. Standard PNG, JPEG and single-frame GIF include white paper. SVG and PDF retain vector outlines and embed raster layers. A layered PSD copy converts each ink stroke to a separate pixel layer. Save the editable .crow first. The reader supports a subset of 8-bit RGB files, including raw, RLE and ZIP channels. It refuses groups, masks, unsupported profiles, effects and extra channels.

The preview retains up to 1,024 edits, 65,536 stored points and 16 MiB of retained raster changes in the undo stack. Combined full-canvas RGBA layers must fit 8 MiB. At 1024 × 768 that allows two paint layers. The same limit applies to all layers when making a PSD copy. The preview refuses extra boards and unfamiliar properties. Keep originals in the existing editor. Browser renderers can interpolate the same width profile differently.

The CPU preview accepts up to 1,024 strokes, 32,768 points and 500,000 pixels of total path length. A gesture that crosses a limit is discarded in full. Removing ink by undoing or erasing frees drawing capacity. The preview reads uncompressed .crow versions 1–3 up to 16 MiB and saves v3 copies. Use the browser editor for older files with filter stacks. A page can have up to 8,192 pixels on either side and at most 16,777,216 pixels in total.

Open the [two-frame project](fixtures/independent.crow) to edit separate ink drawings. Capturing a frame shares the current drawing and records visibility and opacity. Copying a frame gives it an independent drawing. Editing shows the source layers. Use Recapture to replace the selected frame’s visibility and opacity with the current layer settings, then preview or export the GIF. All drawings share the ink limits. Paint layers are supported on shared timelines only.

Try the [layer fixture](fixtures/layers.crow). The blue stroke crosses over red. Reveal the hidden green stroke and raise red two places to the top. Undo three times to restore the original crossing and hide green again. Save a copy and reopen it to check that the hidden green layer is still available.

## Engine contract 0.1.0

All hosts link the `crossdraw-engine` path dependency. The API uses single-owner Rust values. Android retains the drawing across Activity recreation and releases the JNI handle on final destruction. The desktop event loops own the drawing for the window lifetime. Hosts must copy or finish reading the pixel slice before changing the drawing. The surface is opaque RGBA8, tightly packed from top left.

Pass page coordinates and normalized pressure in chronological order. Begin once with `begin`, `begin_raster` or `begin_erase`, append coalesced samples with `push`, then call `end` on release or `cancel` on lost contact. Send hover and zero-pressure releases to the host UI only. A successful `end` can leave the revision unchanged on a miss. Compare `revision` only within one drawing. Undo and Redo advance that counter. Save after ending contact and validate new data before replacing the current drawing.

The [GPU compositor](gpu/README.md) runs independently of the host windows. The hosts still display the CPU preview. The Linux test script requires a Vulkan adapter for the readback tests. A software Vulkan adapter can run these checks.

## Static page sets

`Pages::open` and WASM `Ink.open_pages` read 2 to 16 distinct, equally sized white artboards in an uncompressed v3 project. Pages use separate drawings with independent Undo and Redo. Save writes all boards and preserves names, positions and image chunks. PDF includes every page in project order. Single-image exports use the current board. The desktop and Android previews still use the single-board editor.

These limits apply across the whole set. Use up to 16,777,216 canvas pixels, 8 MiB of raw paint, 1,024 layers and 32,768 stroke points. If combining changes exceeds a limit, undo the extra edit before saving. Animation, linked images, rich groups and text layers require a different workflow. Edit text in a copy to preserve a rich project.

## Static comic proofs

Use the optional engine feature `illustration` to render a single artboard in an uncompressed v3 project. The command takes a one-based page number, two local TrueType fonts for regular and bold sans-serif lettering and a new output path. It refuses to replace files.

```sh
cargo run --manifest-path native/engine/Cargo.toml --frozen --release --features illustration --example illustration -- book.crow 2 Regular.ttf Bold.ttf page-2.png
```

In WASM, `proof_artboard(file, index, regular, bold)` takes three byte arrays and a zero-based index. It returns an opaque, full-size PNG tagged with the project's sRGB or Display P3 profile. Compare nominal pixel values separately from monitor rendering. Use the same fonts for comparisons. Font metrics, shaping, wrapping and antialiasing can differ from a browser export.

The renderer handles translated groups, panel masks made from vector paths, solid vector fills and strokes, pressure outlines, shared symbols, embedded pattern tiles and translated raster layers. Horizontal sans-serif text supports letter spacing and justification. Vertical text keeps East Asian characters upright and rotates other characters clockwise using the browser's column placement. Vertical type requires default features and supports the weight axis. Standalone, full-strength levels, curves, hue and saturation, and color balance adjustments can use luminosity or hue masks. PNG proofs and comic PDFs support Normal, Multiply, Screen, Darken and Lighten on vector paths, rasters, patterns and groups. Text and SVG exports require Normal. PDF also requires Normal on layers clipped to the layer below. Custom profiles, visible effects, rotated layers and unsupported content can prevent proofing. An artboard is limited to 8,192 pixels per side and 8,388,608 pixels in total. Complex paths, many isolated groups or large text runs can exhaust the drawing budget. This read-only path leaves the project unchanged.

Use `illustration transparent book.crow 2 Regular.ttf Bold.ttf page-2.png` or `transparent_artboard` to omit the artboard paper. Painted backgrounds remain. A linked PNG renders from its saved cache without reading the source file. Use `illustration links book.crow` to find its number, then `illustration refresh book.crow 1 sky.png refreshed.crow` to refresh that copy from a selected file of the same name and dimensions. The file digest changes with the pixels. This operation requires untagged, 8-bit sRGB PNG data in an sRGB document. Keep the original project and image together for rollback.

The `illustration` command can also list, enable or disable existing vector masks. Select an entry by its one-based position in the list for that file. The new copy differs only at the visibility flag. To undo an edit after saving, switch that entry back in another new file.

```sh
./illustration masks book.crow
./illustration disable-mask book.crow 1 exposed.crow
./illustration enable-mask exposed.crow 1 restored.crow
```

The Rust and WASM `MaskCopy` editors use the same layer order. In WASM use the zero-based index from `MaskCopy.layers(file)`. Rust takes the board and layer IDs from `list_mask_layers`. In-memory Undo and Redo track each change. Edits require a static board, unambiguous IDs and unlocked ancestors, layer and mask. Only masks on groups and vector layers are listed.

Use `VisibilityCopy.layers(file)` to list supported layers and groups on static boards. Open `new VisibilityCopy(file)` and call `set_visible(index, value)` using the zero-based list index. Undo and redo retain the other visibility flags, including those of children. Use `set_opacity(index, value)` and `set_blend_mode(index, mode)` for opacity and the five supported blend modes. Position, visibility, opacity and blend edits share history. Undoing all edits restores the original bytes. Locked layers, ambiguous paths and animated boards are excluded.

Use `illustration layers book.crow` to list movable layers and their one-based numbers. For example, `illustration move-layer book.crow 2 12 -6 shifted.crow` moves layer number 2 12 pixels right and 6 up in the parent’s coordinates. In Wasm use `can_translate(index)`, `position(index)` and `translate(index, dx, dy)`. A group carries its mask and children with it. Auto-layout children cannot be moved individually. These edits affect the base transform and leave breakpoint overrides intact. Keep raster layers on whole pixels for proof rendering.

Use `illustration pdf book.crow 1,2 Regular.ttf Bold.ttf pages.pdf` for a two-page copy. Panel masks close their last contour implicitly. Visible strokes must agree with the path’s closed flag. Guides stay in the project and do not print. Try `illustration svg native/fixtures/curves.crow 1 wave.svg` to export the guided example as paths.

Artboard PNG proofs and comic PDFs apply up to four active color adjustments per raster layer before masking and blending. A disabled effect is skipped. In a PDF, each adjusted raster keeps its own colors and transparency even if another layer uses the same source image. Artboard SVG export refuses raster layers. Partly transparent colors can round differently from browser pixels, especially at a threshold.

Use **Save panel copy** on the selected layer’s artboard to add a masked group, border, dot tone and empty text layer. Open the copy in the lettering editor to add a caption. Further panels use the next quarter of the page and share the tile. The fifth panel overlaps the first. The command-line equivalent is `illustration panel book.crow 1 new.crow`. Use `bare-panel` to omit lettering for a font-free PNG, PDF or SVG.

Try [curves.crow](fixtures/curves.crow) to move controls and anchors on the canvas. Drag the first handle near the first crossing of the guides. Undo and redo affect one completed drag at a time. **Save split copy** subdivides the selected cubic at its midpoint, including current changes, while leaving the open curve and its history intact.

Use `CubicHandles.layers(file)` in WASM to find editable cubic segments. Open a segment by its list index and adjust either control point or the end anchor. Saving retains the surrounding project bytes. The host mask tools operate separately on existing vector masks in static projects. Try [the mask sample](fixtures/masks.crow) and save a new copy.

## Offline comparison

Run `cargo run --manifest-path native/engine/Cargo.toml --frozen --example reconcile -- base.crow local.crow remote.crow` with copies of the same drawing. The result is `same`, `keep-local`, `take-remote` or `conflict`. The WASM equivalent is `ink.reconcile(base, remote)`. Both compare saved drawing state, ignoring the modification timestamp. Switching the active frame can count as an edit. Neither operation transfers data or replaces files.

To preserve conflicting versions, run `reconcile --keep-both new-folder base.crow local.crow remote.crow`. Use a fresh destination on a filesystem with hard links. This command checks both copies against their inputs and prints their SHA-256 digests. It refuses unrelated drawings and nonconflicting versions.

## Text and color tools

Use [lettering.crow](fixtures/lettering.crow) to try text editing on a separate project copy. The engine and WebAssembly reader list unlocked text layers in uncompressed v3 files, including nested groups and multiple artboards. Select a layer by its board and layer IDs. Editing supports grapheme selection, replacement, Backspace, Undo and Redo. Export replaces only the selected string and payload length, then checks every decoded field and raster chunk against the expected edit. A fully undone copy retains the original bytes.

The file limit is 16 MiB, with 8 MiB of uncompressed raster data and 64 KiB per text string. Locked layers, duplicate identifiers, separate animation cels, per-character styles and per-character transforms are excluded. Existing font, axis, alignment and text box settings stay in the project. Verify text fit and shaping in the full editor.

The standalone text library shapes supplied fonts and edits grapheme selections. The example prints glyph positions. Pass font files in fallback order. Add --vertical to set vertical text. The drawing windows cannot insert text layers yet.

```sh
cargo run --manifest-path native/text/Cargo.toml --locked --example shape -- 'Hello' /path/to/font.ttf
```

The optional engine feature `color` and the WASM preview support explicit ICC conversion. `import_profiled` converts an RGB PNG or RGB/CMYK classic TIFF into a new sRGB paint layer at the origin. The image must fit the page. Imports allow at most 16 MiB per file and 8 MiB of paint across the project. Alpha is preserved. The source profile remains in the original file. Choose the destination profile again when exporting.

`export_profiled` converts the current composite on white paper into tagged RGB PNG, RGB TIFF or CMYK TIFF. The output contains the exact destination ICC bytes. `soft_proof` returns an sRGB preview through a CMYK printer profile. `proof_sample` reports the original and preview RGBA values. Full-frame profile conversions are limited to 8,388,608 pixels. Ordinary PNG and TIFF exports keep their original behavior.

The standalone color tool reads 8-bit PNG and classic TIFF with embedded profiles. Use an RGB monitor profile for display and a bidirectional CMYK printer profile for proofing. The output must be a new file. Sample the converted copy to inspect its channel values. The editor windows still assume sRGB. A soft proof cannot verify paper or ink behavior.

```sh
cargo run --manifest-path native/color/Cargo.toml --locked -- convert source.png display-p3 copy.png
cargo run --manifest-path native/color/Cargo.toml --locked -- proof source.png printer.icc srgb proof.png
cargo run --manifest-path native/color/Cargo.toml --locked -- sample proof.png 0 0
```

## Edit layers of a grouped PSD

The engine and WASM preview can also work on one pixel layer at a time in larger RGB stacks. Use the listed record index, including any folder markers in the numbering. Extract a pixel layer, edit that .crow file and write a new PSD from the exact original. Keep the original layer identity, dimensions, style and bounds. Start each later edit from the latest PSD copy.

```sh
cargo run --manifest-path native/engine/Cargo.toml --locked --example psd_layer -- list drawing.psd
cargo run --manifest-path native/engine/Cargo.toml --locked --example psd_layer -- extract drawing.psd 3 layer.crow
cargo run --manifest-path native/engine/Cargo.toml --locked --example psd_layer -- replace drawing.psd 3 layer.crow copy.psd
cargo run --manifest-path native/engine/Cargo.toml --locked --example psd_layer -- extract drawing.psd 1 sky.crow
cargo run --manifest-path native/engine/Cargo.toml --locked --example psd_layer -- replace-many drawing.psd both.psd 1 sky.crow 3 layer.crow
```

For a batch, extract every layer from the same input and use each index once. The CLI accepts up to 64 MiB of decoded edits. Each copy recomputes the flattened preview once. An RGB-only background must cover the full canvas at the bottom of the stack and remain opaque.

This path accepts normal blending, visible opaque folders and an 8 MiB RGBA canvas. Decoded layer bounds must total at most 64 MiB and the PSD must fit 80 MiB. Unchanged copies are byte-identical. Edited copies preserve the other layer records and channel bytes and regenerate the composite on white. Files with embedded thumbnails are refused up front. The interactive WASM editor shows the stored pixel rectangle at full opacity so that edits stay inside it. Saving restores visibility, placement and opacity. Output requires a new filename on a filesystem that supports hard links.

## Import project copies

The import tool checks only the listed files. Its default inventory reports SHA-256, length and whether a native save and reopen preserves each project. The copy retains the original bytes. Use `--copy` with a new destination folder to publish the entire batch after checking each copy. Existing folders and earlier interrupted imports stay untouched.

For nested projects, pass `--layer-copy` to verify a visibility change, cold reopen and byte-exact undo on an editable static layer. This mode preserves the original file even when the drawing editor cannot render every layer. The inventory reports the count of editable static layers. If the project references external sources, supply each one with `--asset PATH`. The importer verifies the exact base name and SHA-256 before publishing the project and assets to the same new folder. A stored name never authorizes a read. File access grants stay with the source installation. Use separate folders for conflicting base names. Keep the source until you have checked the copy in the intended editor.

```sh
cargo run --manifest-path native/engine/Cargo.toml --locked --example import_copies -- native/fixtures/pressure.crow
cargo run --manifest-path native/engine/Cargo.toml --locked --example import_copies -- --copy ./imported native/fixtures/pressure.crow
cargo run --manifest-path native/engine/Cargo.toml --locked --example import_copies -- --layer-copy --copy ./nested native/fixtures/masks.crow
```

## Build and test

Use Rust and Cargo 1.91.1 from the repository root. Each host has a separate Cargo.lock. The same [pressure fixture](fixtures/pressure.crow) contains a tapered line, a dot and a bent line. Open it on desktop, erase the dot, Undo, Redo, save to a new path and reopen. Confirm that both other paths remain editable.

| Host                     | Build inputs used for the preview                                                     | Checks                                         |
| ------------------------ | ------------------------------------------------------------------------------------- | ---------------------------------------------- |
| Android ARM64 and x86_64 | JDK 21, Gradle 8.14.3, AGP 8.13.0, SDK 36, NDK 27.1.12297006, cargo-ndk 4.1.2         | JVM JNI and instrumented ARM64 device          |
| Linux x86_64             | Wayland, xkbcommon, Gravitas 94b4b5e4927dc044160e5b33d02d5cf003193483                 | Gravitas harness and isolated GTK portal       |
| Windows x86_64           | GNU target with Zig 0.15.2 and MinGW for the cross-build, MSVC target for type checks | Portable tests and Win32 executable in Wine 11 |

On Linux, set GRAVITAS_ROOT to the authorized pinned checkout described in the [Linux instructions](linux/README.md). With Python 3.11+ and a populated default Cargo registry cache, run the frozen input check. It checks local source paths, archived and extracted dependency bytes, declared crate licenses, and the Gravitas UI, XDG, root manifest and license digest. The report covers Rust inputs only. The Gravitas license restricts redistribution. Keep this build local pending release review.

```sh
python3 native/verify-inputs.py
cargo test --locked --manifest-path native/engine/Cargo.toml
bun test tests/native-ink.test.ts
```

The Linux build check needs the dependencies above, Node 24, Bun, wasm-bindgen CLI 0.2.129 and the Rust targets below. It verifies locked source inputs, runs the host tests, checks MSVC and Android compilation, and exercises the pressure fixture in WebAssembly and the browser file codec. The dependency inventory is written to `native/engine/target/dependencies.json`. Device and desktop GUI checks run separately.

```sh
rustup target add aarch64-linux-android x86_64-linux-android x86_64-pc-windows-msvc wasm32-unknown-unknown
native/check-linux.sh
```

The WebAssembly build is a standalone experiment. It reads the same preview subset, supports pressure and erasure, and copies the entire RGBA page to JavaScript on request. The deployed editor and its embed wrappers continue to use their existing renderer.

### Check local preview packages

Use Linux, JDK 21, Binutils and Android Build Tools 36.0.0 on PATH. Set `CROSSDRAW_PREVIEW_CERT_SHA256` to the 64-digit certificate digest from the trusted preview keystore. The command expects this project's debuggable APK, relocatable Linux archive and portable Windows ZIP. It reports hashes, identity, permissions, ELF alignment, JNI names, package contents and native imports as JSON.

```sh
python3 native/verify-artifacts.py preview.apk crossdraw-ink-preview-linux-x86_64.tar.gz windows.zip
```

The import list and runtime marker checks cover known dependencies. Dynamically loaded or embedded runtimes can escape those checks. Production signing and redistribution require separate review.

### Check large drawings

Run `cargo run --manifest-path native/gpu/Cargo.toml --frozen --release --example large` to compare GPU readback and reopened drawings with the immediate CPU image. This exercises sparse ink crossing tile boundaries on 4096 × 4096, 8192 × 2048 and 2048 × 8192 canvases. Larger probes report the 16 Mi pixel limit. Set `CROSSDRAW_REQUIRE_HARDWARE=1` to reject software rendering and CPU fallback. Linux reports the process peak resident set across all runs. It excludes dedicated GPU memory.

### Compare CPU and browser editing

Run the optimized example to generate the pressure samples and native reference. It records wall time for each 96-sample stroke, commit, full RGBA copy, Undo, Redo, save and reopen. Each pass starts on a blank 2048 × 2048 page. The benchmark excludes system input and display latency.

```sh
cargo run --manifest-path native/engine/Cargo.toml --release --locked --example parity_bench > native.json
```

Serve the generated web bindings, [browser benchmark](wasm/parity-bench.mjs) and native.json together on localhost. Import `runParityBench` in the page and pass it the initialized `Ink` class and the parsed native report. Save the returned JSON as browser.json. Check `ok` in both reports. The second native run verifies the browser project's pixels and layer count.

```sh
cargo run --manifest-path native/engine/Cargo.toml --release --locked --example parity_bench -- browser.json > compared.json
```

### Android

Use JDK 21, Android SDK 36, NDK 27.1.12297006 and cargo-ndk 4.1.2. Set ANDROID_HOME and ANDROID_NDK_HOME to those installations. The Gradle wrapper is shared with the existing Android build. The preview uses Android Views and a JNI library, with an independent application ID of `app.crossdraw.inkpreview`. It keeps one manual save in the app's private storage. Each successful private save replaces that slot. Ctrl+O opens a project from the system picker. Ctrl+Shift+S creates a verified provider copy and leaves the private save untouched. Imported projects must be 1024 × 768. Choose an empty, seekable destination that supports non-truncating writes, locking and readback. Downloads and Documents worked with the system picker on the API 37 emulator. Avoid concurrent writes because file locks are advisory. The provider controls file creation and access grants. Tap Layers to open the list. Select a row and use Up, Down, Hide, Show or Delete. Escape closes the panel. Use Brush for ink settings and Export for PNG or SVG. Retry the picker if Android destroyed the original session. A provider can leave a partial destination after a failed write. The pen eraser tip or primary button at contact temporarily enables the stroke eraser.

On short windows or when the layer panel sits below the canvas, scroll the layer commands horizontally. Tab and Shift+Tab reveal offscreen controls. When typing in a dialog, Escape may first leave the text field. Press Escape again to dismiss the dialog.

To edit lettering, open the drawing tool menu (initially **Ink**) and choose **Edit lettering in a copy…**. Pick an uncompressed v3 project such as [lettering.crow](fixtures/lettering.crow), then select a numbered artboard and layer. Only eligible layers appear. The editor changes one plain text string per copy. It leaves the current canvas, recovery draft and source file untouched.

Use Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y within the text editor. Choose **Save Copy** or press Ctrl+S and select a new, empty .crow destination. To edit another layer, reopen that copy through the same menu. Line breaks and tabs are supported within the 64 KiB UTF-8 limit. Rotation preserves the text, selection and local history. Save before closing the app because unsaved lettering is held in memory. Check text fit and font rendering in the full editor.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
(cd native/android && ../../android/gradlew assembleDebug assembleDebugAndroidTest lintDebug)
```

The debug and instrumentation APKs are under `native/android/build/outputs/apk`. Install both on a test device and save any edits before starting instrumentation. It launches the preview and exercises synthetic stylus input. Inspect the returned bundle for PASS in each check. It does not measure physical pen latency.

```sh
adb -s "$ANDROID_SERIAL" shell am instrument -w app.crossdraw.inkpreview.test/app.crossdraw.inkpreview.InputProbe
```

### Linux

Follow [the Wayland build instructions](linux/README.md) for the required Gravitas checkout and portal. Save Copy requires a new filename. Ctrl+O opens a project. A project path can also be passed on the command line.

### Windows

Choose **File → Edit lettering in copy…**, open a .crow file and pick the board and text layer. Ctrl+Z and Ctrl+Y undo and redo typing inside the dialog. Save Copy writes to a new file. The dialog uses Windows Rich Edit in plain text mode. Glyph coverage depends on the installed fonts.

Build on a Windows x64 development machine with the Rust MSVC toolchain, Visual Studio C++ build tools and the Windows SDK. The Win32 host uses pointer history, GDI and native file dialogs. Press C for color. Use the Layers menu or Page Up and Page Down to select strokes. Ctrl+H toggles visibility. Ctrl+Page Up and Ctrl+Page Down reorder the selection. Delete removes it. Drafts live under `%LOCALAPPDATA%\Crossdraw\InkPreview\Recovery`. Ctrl+O opens an ink project. You can also supply one project path on the command line. Save Copy requires a new .crow filename.

Choose **File → Edit layer visibility and opacity in copy…** to edit an uncompressed .crow v3 project while keeping the current canvas open. Choose a layer by board, check Visible or enter an opacity percentage. The list indents grouped layers. Hidden groups still hide their children. Locked layers and animated boards are excluded. Opacity is disabled for layers without a stored value. Ctrl+Z and Ctrl+Y select the layer changed by each history step. Save Copy writes a new .crow file.

On a visible raster layer, choose **Tools → Textured paint…** for Canvas, Burlap, Noise, Brick, Crosshatch or Smooth. Choose a pressure response and set dab spacing, smoothing and tilt boost. Pattern scale is disabled for Noise and Smooth. Smooth also disables texture depth. The brush uses the current paint color, size, opacity, softness and alpha lock. Ctrl+Shift+B saves it as a preset. Press P to return to regular paint.

Choose **View → Tool panel → Thumb rail** to reach Undo, Redo, Brush, Stroke eraser and brush size controls near the lower-right corner. Tab cycles through the enabled controls. Escape returns to the canvas. The rail hides automatically when the window is too small and returns when space allows. Before returning to preview 0.1.2, choose Hidden, Right or Bottom. That build cannot read the Thumb layout or saved textured paint presets. It warns, leaves those files intact and disables affected settings. Reopen the newer build to use them again. Projects live separately.

Use an isolated interactive x64 Windows desktop with Python 3.11 or later, Rustfmt and Clippy. The smoke test briefly takes the foreground, creates a private project and recovery folder, and terminates its own editor processes to test crash recovery. Run these commands in PowerShell from the repository root.

```powershell
cargo fmt --check --manifest-path native/windows/Cargo.toml
cargo clippy --locked --all-targets --target x86_64-pc-windows-msvc --manifest-path native/windows/Cargo.toml -- -D warnings
python -B -m unittest discover -s native/windows/installer
cargo test --locked --release --target x86_64-pc-windows-msvc --manifest-path native/windows/Cargo.toml
cargo build --locked --release --manifest-path native/windows/Cargo.toml --target x86_64-pc-windows-msvc --bin crossdraw-windows --example desktop_smoke
native\windows\target\x86_64-pc-windows-msvc\release\examples\desktop_smoke.exe
```

If you set `CARGO_TARGET_DIR`, use that directory in place of `native\windows\target`. The smoke test checks a Unicode launch path longer than 260 characters, exclusive draft ownership, pointer cancellation, a stale second contact, Undo and Redo, the painted screen pixel, recovery and source preservation. On the restored canvas it checks Tab and Escape focus, enabled labels and Undo and Redo from the rail. It needs an unlocked desktop with the editor visible.

Configure a Pipeline from SCM job using [native/windows/Jenkinsfile](windows/Jenkinsfile). It needs two separate disposable single-executor workers with unlocked interactive desktops. Synthetic input affects the foreground application. Keep other applications and personal files off both desktops.

- Start `windows-x64-interactive` in the Visual Studio x64 developer environment with the Windows SDK, Rust and Python. The job fetches locked crates, runs frozen tests, links the x64 MSVC executable with the static C runtime and exercises crash recovery. It builds a temporary unsigned MSI and checks the package ID, database tables and embedded cabinet. Jenkins records direct DLL dependencies and SHA-256 hashes for the editor and smoke test.
- Provision `windows-x64-clean-interactive` from a fresh x64 Windows 10 version 1809 or later image without Crossdraw, Visual Studio or Rust. Jenkins transfers the two executables and hash list, verifies both digests and runs `examples\desktop_smoke.exe --qualify-windows`. The test sends synthetic Windows pen packets, checks Ctrl+Z and Ctrl+Y against the screen, saves a Unicode project copy through Ctrl+S and checks its stored pressure values. It opens the copy through Ctrl+O in a fresh editor and verifies the screen pixel, recovery state and original bytes. Jenkins archives the build number of Windows, digests and smoke output. The pipeline leaves installation, signing and publication separate.

On an isolated Wine desktop, `examples\desktop_smoke.exe --exercise-copy` exercises the keyboard and file dialogs with a mouse stroke. Windows qualification refuses Wine.

Save open drawings and exit before upgrading or uninstalling. During manual removal, the installer checks for a running copy of the installed executable and its registered immediate predecessor. Close the app and retry if removal stops. The check can miss processes that start later or cannot be queried.

A clean Windows machine still needs an installation cycle with the previous preview MSI and the candidate. Confirm the Start menu and Explorer **Open with** both launch the project, the existing default association survives, and upgrades, uninstall and rollback preserve projects and presets. Test Windows file dialogs, screen readers and keyboard focus. On a pen display, check pressure, barrel and eraser behavior, hover, palm rejection, capture loss and movement across monitors with different scale settings. Linux runs the portable tests. Wine can exercise the Win32 desktop smoke test separately.

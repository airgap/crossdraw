# Native tile compositor

This crate composites committed layers on a local wgpu device and reads back a frame for the caller. The optional `Presenter` copies a frame to an opaque, non-sRGB window surface at its physical pixel dimensions. The CPU engine still owns path rasterization, live gestures, history and file output. A frame contains top-left, tightly packed opaque RGBA8 over white. Input tiles use straight RGBA8 in the document's encoded RGB space. The compute shader multiplies source alpha by layer opacity, blends in stack order and rounds to bytes between layers.

Keep a `Renderer` for the document view. Pass the current `Drawing` to `render` and inspect `Frame::source`. Software Vulkan reports `Source::Wgpu` with `software: true`. During pen contact or erasing, `Source::CpuPreview` borrows the engine's current pixels. Device errors discard the entire partial frame and return CPU pixels with a reason. Call `suspend` to release device resources and `resume` to reinitialize after suspension or failure. Keep rendering and device lifecycle calls off the input dispatch thread. Readback and device teardown can block other views.

Views may render simultaneously. Device creation and teardown wait for active frames to finish to avoid driver and loader races. Each active view owns its own device, queue, pipeline and fixed-size scratch buffers. A replacement drawing or resize regenerates every tile, even at the same revision. The GPU buffers hold eight 256 × 256 source tiles, the batch headers with precomputed alpha tables, a destination tile and 16 readback slots. They total 6,561,836 bytes before driver and queue allocations. Empty tiles stay white. Each readback maps up to 16 painted tiles together. Queued upload payloads are limited to four full batches. Raster layers invalidate the tiles they cover on each render. Budget CPU memory for the engine pixels, the renderer’s cached full frame and the returned copy (64 MiB each at 4096 × 4096), a batch upload and one rasterized source tile. The tests check every channel against the engine. Both paths accumulate vector coverage in straight alpha before compositing. A difference at a half-byte rounding boundary fails qualification, even on a different floating-point implementation.

Run `cargo test --locked -- --nocapture` with a Vulkan or DX12 adapter. The tests require real dispatch and readback. Set `CROSSDRAW_REQUIRE_HARDWARE=1` to reject software adapters for hardware qualification. They compare the shared pressure and layer fixtures, exercise all five blend modes, test the final partial tiles and batches, restart four renderers concurrently and intentionally destroy one device before recreating it.

Run `cargo run --frozen --release --example latency -- 120` for deterministic 12 px and 64 px pressure strokes on a 2048 × 2048 page. Each stroke adds one committed layer. CSV timings in microseconds separate CPU gesture processing, copying the current CPU pixels, and recompositing and reading back the entire page with wgpu. Every frame must match the engine byte for byte on the same adapter. A fallback fails the run. The results exclude operating system event delivery, window presentation and display latency.

Run `cargo run --frozen --example wayland_surface` on a Wayland desktop or `cargo run --frozen --example windows_surface` on Windows. These separate test windows show color quadrants, pressure strokes, a resized drawing and a resumed drawing. Compare each captured client area with the corresponding CPU frame. Captures on a color-managed display may include a display transform.

Pass a fresh surface to `Presenter::new`. Keep the native window alive while it is in use. Suspend at zero size and resume before drawing again. Ordinary suspension keeps the device that configured the surface. On surface or device loss drop the presenter and create a new surface and presenter. The editor previews still use their existing presentation paths.

### Android GLES check

The separate `native/android/gpu-probe` APK exercises the same renderer with GLES. It posts the resulting RGBA bytes through the public Android native window API and checks the displayed result with PixelCopy. This tests repeated edits and readback without requiring a particular EGL window visual. Run on an isolated emulator or test tablet with a landscape content area at least 1301 × 1031 pixels, compile SDK 36, NDK 27.1.12297006 and cargo-ndk. From that directory, with the test device selected in adb, run

```sh
../../../android/gradlew assembleDebug lintDebug
adb install -r build/outputs/apk/debug/gpu-probe-debug.apk
adb shell am instrument -w -r app.crossdraw.gpuprobe/.SurfaceProbe
```

The expected instrument result is `PASS 14 frames`. PixelCopy and a screenshot of the visible surface must both match the engine at every step. After Undo and Redo the probe repeats the unchanged frame twice, moves a pressure point in an independent cel, repeats that cel, then switches back and forth. The two cels share layer IDs and must show distinct geometry. The test package has its own application ID and no access to the editor's private drafts.

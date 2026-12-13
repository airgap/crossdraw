# Crossdraw native ink preview

The three apps use the same Rust drawing and history code. Each opens a white 1024 × 768 page. Use Ctrl+Z to undo, Ctrl+Y or Ctrl+Shift+Z to redo, and Ctrl+S to save. Undo during contact cancels the current stroke. Save before leaving the preview. There is no autosave or crash recovery yet.

A saved project contains the visible ink strokes as editable variable-width vector layers. Reopening rebuilds undo history from those strokes. The redo branch only lives in memory. The preview refuses other project structures, including raster data, extra boards and unfamiliar properties. Keep originals in the existing editor. Browser renderers can interpolate the same width profile differently.

The CPU preview accepts up to 1,024 strokes, 32,768 points and 500,000 pixels of total path length. A gesture that crosses a limit is discarded in full. Undo frees capacity. Input files must be uncompressed v3 and at most 16 MiB. A page can have up to 8,192 pixels on either side and at most 16,777,216 pixels in total.

## Build and test

Run the following from the repository root. The tested Rust version is 1.91.1. Each target has a separate lockfile. The shared engine exposes a borrowed RGBA buffer that includes the in-progress stroke. Hosts own the drawing, serialize access on their UI thread and finish or cancel contact before replacing a document.

```sh
cargo test --locked --manifest-path native/engine/Cargo.toml
```

### Android

Use JDK 21, Android SDK 36, NDK 27.1.12297006 and cargo-ndk 4.1.2. Set ANDROID_HOME and ANDROID_NDK_HOME to those installations. The Gradle wrapper is shared with the existing Android build. The preview uses Android Views and a JNI library, with an independent application ID of `app.crossdraw.inkpreview`. It keeps one manual save in the app's private storage. Each successful save replaces that slot.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
(cd native/android && ../../android/gradlew assembleDebug assembleDebugAndroidTest lintDebug)
```

The debug and instrumentation APKs are under `native/android/build/outputs/apk`. Run the instrumented check on an empty test install. It launches the preview and exercises synthetic stylus input. Inspect the returned bundle for PASS in each check. It does not measure physical pen latency.

```sh
adb -s "$ANDROID_SERIAL" shell am instrument -w app.crossdraw.inkpreview.test/app.crossdraw.inkpreview.InputProbe
```

### Linux

Follow [the Wayland build instructions](linux/README.md) for the required Gravitas checkout and portal. Save Copy requires a new filename. Pass a project path on the command line to reopen it.

### Windows

Build on a Windows x64 development machine with the Rust MSVC toolchain, Visual Studio C++ build tools and the Windows SDK. The Win32 host uses pointer history, GDI and native file dialogs. Ctrl+O opens an ink project. Save Copy requires a new filename.

```sh
cargo test --locked --manifest-path native/windows/Cargo.toml
cargo build --locked --release --manifest-path native/windows/Cargo.toml --target x86_64-pc-windows-msvc
```

Running the Windows crate's tests on Linux exercises the portable editor state and file operations. Check the executable separately on Windows for pointer capture, pressure input, rendering and file dialogs.

#!/bin/sh
set -eu
cd "$(dirname "$0")"
mkdir -p engine/target
python3 verify-retention.py > engine/target/retained-apps.json
python3 verify-inputs.py > engine/target/dependencies.json
for crate in engine color text gpu linux windows android android/gpu-probe wasm; do
    cargo fmt --manifest-path "$crate/Cargo.toml" --check
done
for crate in engine color text gpu windows android; do
    (
        cd "$crate"
        cargo clippy --frozen --all-targets -- -D warnings
        cargo test --frozen
    )
done
cargo test --manifest-path gpu/Cargo.toml --frozen --example large
cargo test --manifest-path engine/Cargo.toml --frozen --example import_copies --example import_settings --example reconcile
cargo clippy --manifest-path engine/Cargo.toml --frozen --all-targets --features illustration -- -D warnings
cargo test --manifest-path engine/Cargo.toml --frozen --features illustration --test color --test illustration --test typography --test clipping --test comic_pdf --test panel --test raster_effects
./linux/linux-cargo clippy --frozen --all-targets -- -D warnings
./linux/linux-cargo test --frozen
cargo clippy --manifest-path windows/Cargo.toml --target x86_64-pc-windows-msvc --all-targets --frozen -- -D warnings
for target in aarch64-linux-android x86_64-linux-android; do
    cargo clippy --manifest-path android/gpu-probe/Cargo.toml --target "$target" --frozen -- -D warnings
    cargo clippy --manifest-path android/Cargo.toml --target "$target" --frozen -- -D warnings
done
(
    cd wasm
    cargo clippy --target wasm32-unknown-unknown --frozen -- -D warnings
    cargo build --release --target wasm32-unknown-unknown --frozen
    output=${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release
    wasm-bindgen --target web --out-dir "$output/pkg" "$output/crossdraw_wasm.wasm"
    printf '%s\n' '{"type":"module"}' > "$output/pkg/package.json"
    node check.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-effects.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-lettering.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-pages.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-panel.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-illustration.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-apng.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-points.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-curve.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-boolean.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-fill.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-dynamics.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-mixer-brush.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-web-smudge.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-lasso.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-photo.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-mixer.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-snap.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-smart.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-comic-export.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-symbol.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-upgrade.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-visibility.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-region.mjs "$output/pkg/crossdraw_wasm.js"
    bun check-sync-edges.mjs "$output/pkg/crossdraw_wasm.js"
)
cd ..
bun test tests/native-ink.test.ts

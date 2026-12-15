//! Tiled native ink composition. Frames use top-left, tightly packed RGBA8 over white.
//! [`Presenter`] shows any frame's bytes unchanged in a native window surface.
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{Arc, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, mpsc},
    time::Duration,
};

use crossdraw_engine::{Blend, Drawing};
use wgpu::BufferUsages as Usage;

mod present;
pub use present::Presenter;

const SIDE: usize = 256;
const BATCH: usize = 8;
const TILE_BYTES: usize = SIDE * SIDE * 4;
const UPLOAD_BYTES: usize = 12 + BATCH * (4 + 256 * 4 + TILE_BYTES);
// Composited tiles share one map and wait per group of this many.
const GROUP: usize = 16;
const READBACK: wgpu::BufferDescriptor<'static> = wgpu::BufferDescriptor {
    label: Some("Readback"),
    size: (GROUP * TILE_BYTES) as u64,
    usage: Usage::MAP_READ.union(Usage::COPY_DST),
    mapped_at_creation: false,
};
// Queued uploads hold staging memory until their submission completes, so a
// page with a thousand layers waits before queuing more than this.
const STAGED_BYTES: usize = 4 * UPLOAD_BYTES;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Wgpu { adapter: String, software: bool },
    CpuPreview,
    CpuFallback(String),
    Suspended,
}

pub struct Frame<'a> {
    pub rgba: Cow<'a, [u8]>,
    pub source: Source,
}

// Concurrent Vulkan device destruction has stalled adapter discovery and
// crashed debug naming in the loader. Allow parallel frames between changes.
static DEVICE_LIFETIME: RwLock<()> = RwLock::new(());

fn exclusive() -> RwLockWriteGuard<'static, ()> {
    // No protected data can be inconsistent. Drop must still run after a panic.
    DEVICE_LIFETIME
        .write()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Held while a device is in use. Never nest it or take `exclusive` inside it.
fn shared() -> RwLockReadGuard<'static, ()> {
    DEVICE_LIFETIME
        .read()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Keeps the first device loss or uncaptured error for the next check.
fn watch(device: &wgpu::Device) -> Arc<OnceLock<String>> {
    let fault = Arc::new(OnceLock::new());
    let lost = fault.clone();
    device.set_device_lost_callback(move |reason, message| {
        lost.get_or_init(|| format!("Device lost ({reason:?}) {message}"));
    });
    let errors = fault.clone();
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
        errors.get_or_init(|| error.to_string());
    }));
    fault
}

pub struct Renderer {
    state: Result<Compute, Source>,
}

impl Renderer {
    pub fn new() -> Self {
        Self {
            state: Compute::open().map_err(Source::CpuFallback),
        }
    }

    /// Drop all device resources while the host is in the background.
    pub fn suspend(&mut self) {
        self.release(Source::Suspended);
    }

    fn release(&mut self, status: Source) {
        let _guard = self.state.is_ok().then(exclusive);
        self.state = Err(status);
    }

    /// A fresh device also lets a host explicitly retry after a lost adapter.
    pub fn resume(&mut self) {
        self.suspend();
        self.state = Compute::open().map_err(Source::CpuFallback);
    }

    /// Only committed layers can be recomposed. Live pressure and eraser hits
    /// stay on the engine's preview until the gesture commits or is cancelled.
    pub fn render<'a>(&mut self, drawing: &'a Drawing) -> Frame<'a> {
        let source = if drawing.has_pending() {
            Source::CpuPreview
        } else {
            match &mut self.state {
                Err(status) => status.clone(),
                Ok(gpu) => match gpu.render(drawing) {
                    Ok(rgba) => {
                        return Frame {
                            rgba: Cow::Owned(rgba),
                            source: gpu.source.clone(),
                        };
                    }
                    Err(error) => {
                        let fallback = Source::CpuFallback(error);
                        self.release(fallback.clone());
                        fallback
                    }
                },
            }
        };
        Frame {
            rgba: Cow::Borrowed(drawing.pixels()),
            source,
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.suspend();
    }
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

struct Compute {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    upload: wgpu::Buffer,
    paper: wgpu::Buffer,
    download: wgpu::Buffer,
    fault: Arc<OnceLock<String>>,
    source: Source,
    cache: Option<Cache>,
}

/// Last successful GPU readback for this device. A tile is reused only when its ordered
/// visible layers carry the same tokens. A token maps to exactly one key, the
/// bit-exact ink source and style, and is kept only for a layer with the same ID
/// and key. Raster layers and layers with effects take a fresh token every frame.
struct Cache {
    size: (u32, u32),
    pixels: Vec<u8>,
    layers: HashMap<String, (u64, Vec<u32>)>,
    tiles: Vec<Vec<u64>>,
    next: u64,
    /// Tiles dispatched by the latest frame.
    composited: usize,
}

impl Cache {
    fn new(width: u32, height: u32) -> Self {
        let tiles = (width as usize).div_ceil(SIDE) * (height as usize).div_ceil(SIDE);
        Self {
            size: (width, height),
            pixels: vec![255; width as usize * height as usize * 4],
            layers: HashMap::new(),
            tiles: vec![Vec::new(); tiles],
            next: 0,
            composited: 0,
        }
    }

    fn fresh(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

impl Compute {
    fn open() -> Result<Self, String> {
        // Declare first so partially initialized resources drop before the guard.
        let _guard = exclusive();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .map_err(|e| e.to_string())?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let fault = watch(&device);
        let shader = device.create_shader_module(wgpu::include_wgsl!("composite.wgsl"));
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Ink compositor"),
            layout: None,
            module: &shader,
            entry_point: Some("composite"),
            compilation_options: Default::default(),
            cache: None,
        });
        if let Some(error) = fault.get() {
            return Err(error.clone());
        }
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let upload = buffer(
            "Layer batch",
            UPLOAD_BYTES,
            Usage::STORAGE | Usage::COPY_DST,
        );
        let paper = buffer("Paper tile", TILE_BYTES, Usage::STORAGE | Usage::COPY_SRC);
        let download = device.create_buffer(&READBACK);
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Ink tiles"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: upload.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: paper.as_entire_binding(),
                },
            ],
        });
        if let Some(error) = fault.get() {
            return Err(error.clone());
        }
        Ok(Self {
            device,
            queue,
            pipeline,
            bindings,
            upload,
            paper,
            download,
            fault,
            source: Source::Wgpu {
                adapter: format!("{} ({:?})", info.name, info.backend),
                software: info.device_type == wgpu::DeviceType::Cpu,
            },
            cache: None,
        })
    }

    fn render(&mut self, d: &Drawing) -> Result<Vec<u8>, String> {
        let _guard = shared();
        self.device
            .poll(wgpu::PollType::Poll)
            .map_err(|e| e.to_string())?;
        if let Some(error) = self.fault.get() {
            return Err(error.clone());
        }
        let (width, height) = (d.width(), d.height());
        // Taken so a failed frame drops every tile it may have left half written.
        let mut cache = self
            .cache
            .take()
            .filter(|c| c.size == (width, height))
            .unwrap_or_else(|| Cache::new(width, height));
        cache.composited = 0;
        let mut layers = HashMap::with_capacity(cache.layers.len());
        let mut visible = Vec::with_capacity(d.layer_count());
        for i in 0..d.layer_count() {
            if d.layer_visible(i) != Some(true) {
                continue;
            }
            let opacity = d.layer_opacity(i).ok_or("Missing layer opacity")?;
            let mode: u32 = match d.layer_blend(i).ok_or("Missing blend mode")? {
                Blend::Normal => 0,
                Blend::Multiply => 1,
                Blend::Screen => 2,
                Blend::Darken => 3,
                Blend::Lighten => 4,
            };
            let mut token = cache.fresh();
            if let (Some(mut key), Some(id)) = (d.ink_tile_source(i), d.layer_id(i)) {
                key.extend([opacity.to_bits(), mode]);
                if let Some((old, _)) = cache.layers.remove(id).filter(|(_, old)| *old == key) {
                    token = old;
                }
                layers.insert(id.to_owned(), (token, key));
            }
            let bounds = d.layer_bounds(i).ok_or("Missing layer bounds")?;
            visible.push((i, bounds, opacity, mode, token));
        }
        cache.layers = layers;
        let columns = (width as usize).div_ceil(SIDE);
        let mut intersecting = Vec::with_capacity(visible.len());
        let mut input = Vec::with_capacity(UPLOAD_BYTES);
        let mut group = Vec::with_capacity(GROUP);
        let mut staged = 0;
        for y in (0..height).step_by(SIDE) {
            for x in (0..width).step_by(SIDE) {
                let w = (width - x).min(SIDE as u32);
                let h = (height - y).min(SIDE as u32);
                let pixels = w * h;
                let tile = y as usize / SIDE * columns + x as usize / SIDE;
                intersecting.clear();
                for layer @ &(_, [l, t, r, b], ..) in &visible {
                    if l < x + w && r > x && t < y + h && b > y {
                        intersecting.push(layer);
                    }
                }
                let cached = &mut cache.tiles[tile];
                if cached
                    .iter()
                    .copied()
                    .eq(intersecting.iter().map(|layer| layer.4))
                {
                    continue;
                }
                cached.clear();
                if intersecting.is_empty() {
                    // A formerly painted tile may have lost its last visible layer.
                    for row in y..y + h {
                        let start = (row * width + x) as usize * 4;
                        cache.pixels[start..start + w as usize * 4].fill(255);
                    }
                    continue;
                }
                let mut remaining = &intersecting[..];
                let mut first = true;
                loop {
                    let (batch, tail) = remaining.split_at(remaining.len().min(BATCH));
                    input.clear();
                    input.extend(pixels.to_le_bytes());
                    input.extend((batch.len() as u32).to_le_bytes());
                    input.extend(u32::from(first).to_le_bytes());
                    for &&(i, _, opacity, mode, _) in batch {
                        // GPU division by 255 can cross a half-byte boundary.
                        for a in 0..=255u8 {
                            input.extend((opacity * f32::from(a) / 255.).to_le_bytes());
                        }
                        input.extend(mode.to_le_bytes());
                        d.append_layer_tile(i, [x, y, w, h], &mut input)?;
                    }
                    if staged + input.len() > STAGED_BYTES {
                        self.wait()?;
                        staged = 0;
                    }
                    staged += input.len();
                    let target = tail.is_empty().then_some(group.len());
                    self.dispatch(&input, pixels, target)?;
                    if tail.is_empty() {
                        break;
                    }
                    remaining = tail;
                    first = false;
                }
                cached.extend(intersecting.iter().map(|layer| layer.4));
                cache.composited += 1;
                group.push([x, y, w, h]);
                if group.len() == GROUP {
                    self.read(&group, width, &mut cache.pixels)?;
                    group.clear();
                    staged = 0;
                }
            }
        }
        if !group.is_empty() {
            self.read(&group, width, &mut cache.pixels)?;
        }
        // Frame owns its pixels, so later edits cannot change an already presented frame.
        let output = cache.pixels.clone();
        self.cache = Some(cache);
        Ok(output)
    }

    /// Maps the group's readback slots once and copies each tile into the frame.
    fn read(&mut self, tiles: &[[u32; 4]], width: u32, output: &mut [u8]) -> Result<(), String> {
        let len = (tiles.len() * TILE_BYTES) as u64;
        let (tx, rx) = mpsc::channel();
        self.download
            .map_async(wgpu::MapMode::Read, ..len, move |result| {
                // A timed-out poll can drop the receiver before device cleanup.
                let _ = tx.send(result);
            });
        self.wait()?;
        rx.try_recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mapped = self.download.get_mapped_range(..len);
        for (slot, &[x, y, w, h]) in mapped.chunks_exact(TILE_BYTES).zip(tiles) {
            let rows = slot[..(w * h * 4) as usize].chunks_exact(w as usize * 4);
            for (row, data) in rows.enumerate() {
                let start = ((y as usize + row) * width as usize + x as usize) * 4;
                output[start..start + data.len()].copy_from_slice(data);
            }
        }
        drop(mapped);
        self.download.unmap();
        // The Android emulator's GLES translator can return the previous tile
        // group when the same buffer is mapped again, even after a GPU wait.
        #[cfg(target_os = "android")]
        if self.device.adapter_info().backend == wgpu::Backend::Gl {
            self.download = self.device.create_buffer(&READBACK);
        }
        Ok(())
    }

    fn wait(&self) -> Result<(), String> {
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(5)),
            })
            .map_err(|e| e.to_string())?;
        if let Some(error) = self.fault.get() {
            return Err(error.clone());
        }
        Ok(())
    }

    /// `slot` marks a tile's final layer batch, whose result goes to that readback slot.
    fn dispatch(&self, input: &[u8], pixels: u32, slot: Option<usize>) -> Result<(), String> {
        if let Some(error) = self.fault.get() {
            return Err(error.clone());
        }
        self.queue.write_buffer(&self.upload, 0, input);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bindings, &[]);
            pass.dispatch_workgroups(pixels.div_ceil(64), 1, 1);
        }
        if let Some(slot) = slot {
            encoder.copy_buffer_to_buffer(
                &self.paper,
                0,
                &self.download,
                (slot * TILE_BYTES) as u64,
                u64::from(pixels) * 4,
            );
        }
        self.queue.submit([encoder.finish()]);
        if let Some(error) = self.fault.get() {
            return Err(error.clone());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destroyed_device_falls_back_and_can_be_rebuilt() {
        let mut renderer = Renderer::new();
        let d = Drawing::decode(include_bytes!("../../fixtures/layers.crow")).unwrap();
        let gpu = renderer.state.as_ref().expect("a native wgpu adapter");
        {
            let _guard = exclusive();
            gpu.device.destroy();
        }
        let frame = renderer.render(&d);
        assert!(
            matches!(frame.source, Source::CpuFallback(_)),
            "{:?}",
            frame.source
        );
        assert!(std::ptr::eq(frame.rgba.as_ref(), d.pixels()));
        assert_eq!(renderer.render(&d).source, frame.source);
        println!("After device.destroy() {:?}", frame.source);
        renderer.resume();
        let frame = renderer.render(&d);
        assert!(
            matches!(frame.source, Source::Wgpu { .. }),
            "{:?}",
            frame.source
        );
        assert!(frame.rgba.as_ref() == d.pixels());
    }

    fn ink(d: &mut Drawing, rgb: u32, from: (f32, f32), to: (f32, f32)) {
        d.set_brush(rgb, 10.).unwrap();
        d.begin(from.0, from.1, 0.6);
        d.push(to.0, to.1, 1.);
        assert!(d.end());
    }

    fn assert_matches_engine(renderer: &mut Renderer, d: &Drawing, what: &str) {
        let frame = renderer.render(d);
        assert!(
            matches!(frame.source, Source::Wgpu { .. }),
            "{what}: {:?}",
            frame.source
        );
        let (rendered, engine) = (frame.rgba.as_ref(), d.pixels());
        assert_eq!(rendered.len(), engine.len(), "{what}: frame size");
        if let Some(first) = rendered.iter().zip(engine).position(|(a, b)| a != b) {
            let pixel = first / 4;
            panic!(
                "{what}: first difference at x {} y {} channel {}: frame {} engine {}",
                pixel % d.width() as usize,
                pixel / d.width() as usize,
                first % 4,
                rendered[first],
                engine[first],
            );
        }
    }

    fn nonempty_tiles(d: &Drawing) -> usize {
        let mut count = 0;
        for y in (0..d.height()).step_by(SIDE) {
            for x in (0..d.width()).step_by(SIDE) {
                let hit = (0..d.layer_count()).any(|i| {
                    let [l, t, r, b] = d.layer_bounds(i).unwrap();
                    l < x + SIDE as u32 && r > x && t < y + SIDE as u32 && b > y
                });
                count += usize::from(hit);
            }
        }
        count
    }

    #[test]
    fn mixed_edge_and_blank_tiles_span_readback_groups() {
        let mut renderer = Renderer::new();
        // 9 × 6 tiles. The last column is 2 px wide and the last row 20 px high.
        let mut d = Drawing::new(2050, 1300).unwrap();
        assert_matches_engine(&mut renderer, &d, "Blank edge canvas");
        // More than one layer batch accumulates in tile (0, 0).
        let heavy = 3 * BATCH / 2;
        for i in 0..heavy {
            let offset = 20. + 12. * i as f32;
            ink(
                &mut d,
                (0x10_2040 * (i as u32 + 1)) & 0xffffff,
                (offset, 30.),
                (offset + 40., 200.),
            );
        }
        let columns = 2050usize.div_ceil(SIDE);
        let rows = 1300usize.div_ceil(SIDE);
        for ty in 0..rows {
            for tx in 0..columns {
                if (tx + ty) % 2 == 1 || (tx, ty) == (0, 0) {
                    continue;
                }
                let left = (tx * SIDE) as f32;
                let top = (ty * SIDE) as f32;
                let right = (left + SIDE as f32).min(2050.);
                let bottom = (top + SIDE as f32).min(1300.);
                let (cx, cy) = ((left + right) / 2., (top + bottom) / 2.);
                ink(
                    &mut d,
                    (tx as u32 * 0x1f + ty as u32 * 0x3d00) & 0xffffff,
                    (cx - 30., cy),
                    (cx + 30., cy),
                );
            }
        }
        let nonempty = nonempty_tiles(&d);
        assert!(
            nonempty > GROUP && nonempty < columns * rows,
            "{nonempty} of {} tiles have ink",
            columns * rows
        );
        assert_matches_engine(&mut renderer, &d, "Checkerboard ink");

        for _ in 0..heavy {
            d.delete_layer(0).unwrap();
        }
        assert!(nonempty_tiles(&d) < nonempty);
        assert_matches_engine(&mut renderer, &d, "Tile (0, 0) cleared");
        let frame = renderer.render(&d);
        for row in frame.rgba.chunks_exact(2050 * 4).take(SIDE) {
            assert!(row[..SIDE * 4].iter().all(|&c| c == 255));
        }

        let blank = Drawing::new(2050, 1300).unwrap();
        assert_matches_engine(&mut renderer, &blank, "Blank after ink");
    }

    #[test]
    fn raster_blends_match_engine_on_edge_tiles() {
        let mut renderer = Renderer::new();
        let (width, height) = (300, 260);
        let mut d = Drawing::new(width, height).unwrap();
        // Alpha stays 0 or 255 so GPU division cannot land on a different rounding tie.
        let raster = |opaque: &dyn Fn(u32, u32) -> bool| {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = if opaque(x, y) { 255 } else { 0 };
                    rgba.extend([(x * 7) as u8, (y * 5) as u8, (x + y) as u8, a]);
                }
            }
            rgba
        };
        let half = d
            .add_raster("Half".into(), raster(&|x, _| x < width / 2))
            .unwrap();
        d.set_layer_style(half, 0.5, Blend::Normal).unwrap();
        ink(&mut d, 0x3366cc, (20., 240.), (290., 20.));
        let checks = d
            .add_raster("Checks".into(), raster(&|x, y| (x / 16 + y / 16) % 2 == 0))
            .unwrap();
        d.set_layer_style(checks, 1., Blend::Multiply).unwrap();
        assert_matches_engine(&mut renderer, &d, "Raster blends");
    }

    #[test]
    fn largest_canvases_composite_sparse_ink() {
        let mut renderer = Renderer::new();
        for (width, height) in [(4096, 4096), (8192, 2048)] {
            let mut d = Drawing::new(width, height).unwrap();
            assert_matches_engine(&mut renderer, &d, &format!("Blank {width}x{height}"));
            let (w, h) = (width as f32, height as f32);
            ink(&mut d, 0xcc2200, (10., 10.), (300., 40.));
            ink(
                &mut d,
                0x0044aa,
                (w / 2. - 200., h / 2.),
                (w / 2. + 200., h / 2. + 30.),
            );
            ink(&mut d, 0x118833, (w - 5., h - 5.), (w - 300., h - 40.));
            assert!(nonempty_tiles(&d) < (width as usize / SIDE) * (height as usize / SIDE));
            assert_matches_engine(&mut renderer, &d, &format!("Sparse {width}x{height}"));
        }
    }
    fn composited(renderer: &Renderer) -> usize {
        let gpu = renderer.state.as_ref().expect("a native wgpu adapter");
        gpu.cache.as_ref().map_or(0, |c| c.composited)
    }

    #[test]
    fn sparse_appends_composite_only_touched_tiles() {
        let mut renderer = Renderer::new();
        let mut d = Drawing::new(2048, 2048).unwrap();
        assert_matches_engine(&mut renderer, &d, "Blank 2048x2048");
        assert_eq!(composited(&renderer), 0);
        for i in 0..120u32 {
            let x = 40. + (i * 173 % 1900) as f32;
            let y = 40. + (i * 311 % 1900) as f32;
            // About 64 px long, so its bounds reach at most 2 × 2 tiles.
            ink(&mut d, i * 0x01_0305, (x, y), (x + 45., y + 45.));
            if i % 30 == 29 {
                assert_matches_engine(&mut renderer, &d, &format!("Stroke {i}"));
            } else {
                let source = renderer.render(&d).source;
                assert!(matches!(source, Source::Wgpu { .. }), "{source:?}");
            }
            let count = composited(&renderer);
            assert!(
                (1..=4).contains(&count),
                "Stroke {i} composited {count} tiles"
            );
        }
        assert_matches_engine(&mut renderer, &d, "Unchanged");
        assert_eq!(composited(&renderer), 0);
    }

    #[test]
    fn cached_tiles_follow_every_layer_edit() {
        let mut renderer = Renderer::new();
        // 3 × 3 tiles with narrow right and bottom edges. Every stroke shares a tile
        // with another, so reordering changes composited tiles too.
        let mut d = Drawing::new(600, 520).unwrap();
        ink(&mut d, 0xcc2200, (20., 20.), (300., 80.));
        ink(&mut d, 0x0044aa, (280., 300.), (580., 500.));
        ink(&mut d, 0x118833, (120., 470.), (290., 40.));
        assert_matches_engine(&mut renderer, &d, "Initial");
        let saved = d.encode().unwrap();
        type Edit = (&'static str, fn(&mut Drawing));
        let edits: &[Edit] = &[
            ("Undo", |d| assert!(d.undo())),
            ("Redo", |d| assert!(d.redo())),
            ("Hide", |d| d.toggle_layer(1).unwrap()),
            ("Show", |d| d.toggle_layer(1).unwrap()),
            ("Opacity", |d| {
                d.set_layer_style(0, 0.4, Blend::Normal).unwrap()
            }),
            ("Blend", |d| {
                d.set_layer_style(1, 1., Blend::Multiply).unwrap()
            }),
            ("Reorder", |d| d.move_layer(0, 2).unwrap()),
            ("Drag", |d| d.translate_layer(1, 37., -21.).unwrap()),
            ("Brush", |d| d.set_layer_brush(2, 0x8800ff, 24.).unwrap()),
            ("Point", |d| d.move_point_xy(0, 0, 590., 10.).unwrap()),
            ("Delete", |d| d.delete_layer(1).unwrap()),
            ("Undo delete", |d| assert!(d.undo())),
            ("Undo point", |d| assert!(d.undo())),
        ];
        for &(what, edit) in edits {
            edit(&mut d);
            assert_matches_engine(&mut renderer, &d, what);
            assert!(composited(&renderer) > 0, "{what} recomposited no tile");
        }
        assert_matches_engine(&mut renderer, &d, "Unchanged");
        assert_eq!(composited(&renderer), 0);

        let (x, y, _) = d.layer_point(0, 0).unwrap();
        d.move_point(0, 0, x, y, 0.23).unwrap();
        assert_matches_engine(&mut renderer, &d, "Width only");
        assert!(composited(&renderer) > 0);
        d.add_adjustment(0, crossdraw_engine::Adjustment::Invert)
            .unwrap();
        for action in ["Added effect", "Retained effect"] {
            assert_matches_engine(&mut renderer, &d, action);
            assert!(composited(&renderer) > 0);
        }
        assert!(d.undo());
        assert_matches_engine(&mut renderer, &d, "Undo effect");
        assert_matches_engine(&mut renderer, &d, "After effect");
        assert_eq!(composited(&renderer), 0);
        let mut cleared = Drawing::decode(&saved).unwrap();
        for i in 0..cleared.layer_count() {
            cleared.toggle_layer(i).unwrap();
        }
        assert_matches_engine(&mut renderer, &cleared, "All hidden");
        assert_eq!(composited(&renderer), 0);

        // The same layer IDs with other geometry, then the saved geometry again.
        let mut moved = Drawing::decode(&saved).unwrap();
        moved.translate_layer(0, 5., 5.).unwrap();
        assert_matches_engine(&mut renderer, &moved, "Dragged reload");
        let reloaded = Drawing::decode(&saved).unwrap();
        assert_eq!(reloaded.layer_id(0), moved.layer_id(0));
        assert_matches_engine(&mut renderer, &reloaded, "Same ID reload");

        // Replacements with equal revisions, then equal pixels under new IDs.
        let build = |offset: f32| {
            let mut d = Drawing::new(600, 520).unwrap();
            ink(&mut d, 0x334455, (50. + offset, 50.), (250., 200. + offset));
            d
        };
        let (a, b) = (build(0.), build(30.));
        assert_eq!(a.revision(), b.revision());
        assert_matches_engine(&mut renderer, &a, "Replacement");
        assert_matches_engine(&mut renderer, &b, "Same revision replacement");
        assert_matches_engine(&mut renderer, &build(30.), "Same pixels replacement");
        let copy = Drawing::decode(&b.encode().unwrap()).unwrap();
        assert_matches_engine(&mut renderer, &copy, "Same pixels reload");

        // Raster layers have no exact snapshot, so every tile they reach recomposites.
        let mut r = Drawing::new(600, 520).unwrap();
        r.new_raster().unwrap();
        ink(&mut r, 0x223344, (10., 10.), (590., 510.));
        assert_matches_engine(&mut renderer, &r, "Raster");
        assert_matches_engine(&mut renderer, &r, "Unchanged raster");
        assert_eq!(composited(&renderer), 9);
    }

    #[test]
    fn independent_cels_and_pending_ink_do_not_reuse_other_frames() {
        let mut renderer = Renderer::new();
        let mut d = Drawing::new(540, 268).unwrap();
        ink(&mut d, 0x447faa, (54., 16.), (335., 254.));
        d.capture_frame(100).unwrap();
        let next = d.copy_frame(0).unwrap();
        assert_matches_engine(&mut renderer, &d, "Copied cel");
        let first = d.pixels().to_vec();
        d.begin(45., 207., 0.5);
        d.push(299., 34., 1.);
        let preview = renderer.render(&d);
        assert_eq!(preview.source, Source::CpuPreview);
        assert_eq!(preview.rgba.as_ref(), d.pixels());
        assert!(d.end());
        let second = d.pixels().to_vec();
        assert_ne!(first, second);
        for index in [0, next, 0, next] {
            d.select_frame(index).unwrap();
            assert_eq!(d.pixels(), if index == 0 { &first } else { &second });
            assert_matches_engine(&mut renderer, &d, "Switched cel");
            assert_matches_engine(&mut renderer, &d, "Same cel");
            assert_eq!(composited(&renderer), 0);
        }
    }

    #[test]
    fn suspension_and_device_loss_drop_cached_tiles() {
        let mut renderer = Renderer::new();
        let mut d = Drawing::new(600, 520).unwrap();
        ink(&mut d, 0xcc2200, (20., 20.), (580., 500.));
        assert_matches_engine(&mut renderer, &d, "Warm");
        renderer.suspend();
        assert_eq!(renderer.render(&d).source, Source::Suspended);
        renderer.resume();
        assert_matches_engine(&mut renderer, &d, "Resumed");
        assert_eq!(composited(&renderer), nonempty_tiles(&d));
        {
            let gpu = renderer.state.as_ref().expect("a native wgpu adapter");
            let _guard = exclusive();
            gpu.device.destroy();
        }
        ink(&mut d, 0x0044aa, (300., 30.), (40., 480.));
        let source = renderer.render(&d).source;
        assert!(matches!(source, Source::CpuFallback(_)), "{source:?}");
        renderer.resume();
        assert_matches_engine(&mut renderer, &d, "Rebuilt after loss");
        assert_eq!(composited(&renderer), nonempty_tiles(&d));
    }
}

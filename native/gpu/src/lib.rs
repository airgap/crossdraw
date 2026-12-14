//! Tiled native ink composition. Frames use top-left, tightly packed RGBA8 over white.
use std::{
    borrow::Cow,
    sync::{Arc, OnceLock, mpsc},
    time::Duration,
};

use crossdraw_engine::{Blend, Drawing};
use wgpu::BufferUsages as Usage;

const SIDE: usize = 256;
const BATCH: usize = 8;
const TILE_BYTES: usize = SIDE * SIDE * 4;
const UPLOAD_BYTES: usize = 12 + BATCH * (8 + TILE_BYTES);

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
        self.state = Err(Source::Suspended);
    }

    /// A fresh device also lets a host explicitly retry after a lost adapter.
    pub fn resume(&mut self) {
        *self = Self::new();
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
                        self.state = Err(fallback.clone());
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
}

impl Compute {
    fn open() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .map_err(|e| e.to_string())?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let fault = Arc::new(OnceLock::new());
        let lost = fault.clone();
        device.set_device_lost_callback(move |reason, message| {
            lost.get_or_init(|| format!("Device lost ({reason:?}) {message}"));
        });
        let errors = fault.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            errors.get_or_init(|| error.to_string());
        }));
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
        let download = buffer("Readback", TILE_BYTES, Usage::MAP_READ | Usage::COPY_DST);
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
        })
    }

    fn render(&mut self, d: &Drawing) -> Result<Vec<u8>, String> {
        self.device
            .poll(wgpu::PollType::Poll)
            .map_err(|e| e.to_string())?;
        if let Some(error) = self.fault.get() {
            return Err(error.clone());
        }
        let visible: Vec<_> = (0..d.layer_count())
            .filter(|&i| d.layer_visible(i) == Some(true))
            .map(|i| (i, d.layer_bounds(i).expect("existing layer index")))
            .collect();
        let mut intersecting = Vec::with_capacity(visible.len());
        let (width, height) = (d.width(), d.height());
        let mut output = vec![0; width as usize * height as usize * 4];
        let mut input = Vec::with_capacity(UPLOAD_BYTES);
        // Only scratch buffers persist. A new drawing can have an identical
        // revision and dimensions to its predecessor with entirely different ink.
        for y in (0..height).step_by(SIDE) {
            for x in (0..width).step_by(SIDE) {
                let w = (width - x).min(SIDE as u32);
                let h = (height - y).min(SIDE as u32);
                let pixels = w * h;
                intersecting.clear();
                for &(index, [l, t, r, b]) in &visible {
                    if l < x + w && r > x && t < y + h && b > y {
                        intersecting.push(index);
                    }
                }
                let mut remaining = &intersecting[..];
                let mut first = true;
                loop {
                    let (batch, tail) = remaining.split_at(remaining.len().min(BATCH));
                    input.clear();
                    input.extend(pixels.to_le_bytes());
                    input.extend((batch.len() as u32).to_le_bytes());
                    input.extend(u32::from(first).to_le_bytes());
                    for &i in batch {
                        let opacity = d.layer_opacity(i).ok_or("Missing layer opacity")?;
                        let mode: u32 = match d.layer_blend(i).ok_or("Missing blend mode")? {
                            Blend::Normal => 0,
                            Blend::Multiply => 1,
                            Blend::Screen => 2,
                            Blend::Darken => 3,
                            Blend::Lighten => 4,
                        };
                        input.extend(opacity.to_le_bytes());
                        input.extend(mode.to_le_bytes());
                        d.append_layer_tile(i, [x, y, w, h], &mut input)?;
                    }
                    self.dispatch(&input, pixels, tail.is_empty())?;
                    if tail.is_empty() {
                        break;
                    }
                    remaining = tail;
                    first = false;
                }
                let mapped = self.download.get_mapped_range(..u64::from(pixels) * 4);
                for (row, data) in mapped.chunks_exact(w as usize * 4).enumerate() {
                    let start = ((y as usize + row) * width as usize + x as usize) * 4;
                    output[start..start + data.len()].copy_from_slice(data);
                }
                drop(mapped);
                self.download.unmap();
            }
        }
        Ok(output)
    }

    fn dispatch(&self, input: &[u8], pixels: u32, last: bool) -> Result<(), String> {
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
        let len = u64::from(pixels) * 4;
        if last {
            encoder.copy_buffer_to_buffer(&self.paper, 0, &self.download, 0, len);
        }
        let submission = self.queue.submit([encoder.finish()]);
        if let Some(error) = self.fault.get() {
            return Err(error.clone());
        }
        let (tx, rx) = mpsc::channel();
        if last {
            self.download
                .map_async(wgpu::MapMode::Read, ..len, move |result| {
                    // A timed-out poll can drop the receiver before device cleanup.
                    let _ = tx.send(result);
                });
        }
        // Backpressure bounds queue staging even on a page with a thousand layers.
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(5)),
            })
            .map_err(|e| e.to_string())?;
        if let Some(error) = self.fault.get() {
            return Err(error.clone());
        }
        if last {
            rx.try_recv()
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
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
        gpu.device.destroy();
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
}

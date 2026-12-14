//! Window presentation of frame bytes, without colour conversion or scaling.
use std::{
    borrow::Cow,
    sync::{Arc, OnceLock},
    time::Duration,
};

use crate::{Frame, exclusive, shared, watch};

const TIMEOUT: Duration = Duration::from_secs(5);

// One triangle covers the target. Fragment centres truncate to the texel with the
// same coordinates because the frame texture and the target have the same size.
const SHADER: &str = r"
@group(0) @binding(0) var frame: texture_2d<f32>;

@vertex
fn cover(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(corner * vec2f(2., -2.) + vec2f(-1., 1.), 0., 1.);
}

@fragment
fn copy(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(textureLoad(frame, vec2u(at.xy), 0).rgb, 1.);
}
";

/// Shows frames in one native window surface, using a separate device.
///
/// Every source is presented, including `CpuPreview`, fallback and suspended
/// frames, because `Frame::rgba` always holds the pixels to show. The bytes reach
/// a linear `Rgba8Unorm` or `Bgra8Unorm` swap chain unchanged, one frame pixel per
/// window pixel, with opaque alpha. There is no other presentation path.
///
/// `present` errors that only skip the frame, such as an occluded window, an
/// image acquire timeout or a frame of the wrong length, leave the presenter
/// usable.
///
/// The presenter keeps one device for the whole life of its surface. A
/// configured swap chain belongs to the device that configured it, and wgpu
/// 29 rebuilds an existing swap chain through whichever device configures it
/// next: Vulkan releases the old images and passes the old swap chain as
/// `oldSwapchain` to the new device, and DX12 resizes the old swap chain,
/// which stays bound to the old device's queue. So `suspend` and `resume`
/// keep the device and only forget the swap chain size, and no other device
/// ever configures the surface.
///
/// Device loss, GPU errors, a GPU timeout or a lost surface release the device
/// for good. `present` and `resume` then return that reason, and the caller
/// must drop this presenter and create a new surface and presenter.
///
/// Device creation and teardown wait for every renderer's active frame, like
/// `Renderer`. Swap chain configuration only uses the presenter's device.
pub struct Presenter<'w> {
    state: State,
    // A configured swap chain keeps its device alive, so the surface is
    // dropped explicitly while the device lock is held.
    surface: Option<wgpu::Surface<'w>>,
}

const SUSPENDED: &str = "The presenter is suspended. Call resume";

enum State {
    Active(Gpu),
    /// Keeps the device that configured the surface, so `resume` reuses it.
    Suspended(Gpu),
    /// The device was released. The surface may still hold a swap chain of
    /// that device, so no other device may configure it.
    Failed(String),
}

impl<'w> Presenter<'w> {
    /// Opens a device that can present to `surface`. Wayland surfaces need an
    /// instance created with the display handle or a surface created with both handles.
    ///
    /// `surface` must not have been configured yet, because its swap chain
    /// would belong to another device.
    pub fn new(instance: &wgpu::Instance, surface: wgpu::Surface<'w>) -> Result<Self, String> {
        let _guard = exclusive();
        if surface.get_configuration().is_some() {
            // Dropping it unconfigures it with the device that configured it.
            drop(surface);
            return Err(
                "The surface is already configured by another device. Pass a new surface".into(),
            );
        }
        match open(instance, &surface) {
            Ok(gpu) => Ok(Self {
                state: State::Active(gpu),
                surface: Some(surface),
            }),
            Err(error) => {
                drop(surface);
                Err(error)
            }
        }
    }

    /// Shows a tightly packed, top-left RGBA8 frame of `width` × `height`.
    ///
    /// The swap chain is resized to exactly that size, which must be the
    /// window's current client area or Wayland buffer size in physical pixels.
    /// The presenter cannot check it. On DX12 a mismatched client area
    /// stretches the image. On Vulkan the result depends on the window system
    /// and driver, from an outdated swap chain that skips the frame to a
    /// Wayland buffer that silently resizes the window. Returns after the GPU
    /// has finished the copy and the image is queued for display.
    pub fn present(&mut self, width: u32, height: u32, frame: &Frame<'_>) -> Result<(), String> {
        let surface = self.surface.as_ref().expect("the surface lives until drop");
        let gpu = match &mut self.state {
            State::Active(gpu) => gpu,
            State::Suspended(_) => return Err(SUSPENDED.into()),
            State::Failed(reason) => return Err(reason.clone()),
        };
        match gpu.present(surface, width, height, &frame.rgba) {
            Ok(()) => Ok(()),
            Err(Failure::Skip(reason)) => Err(reason),
            Err(Failure::Fatal(reason)) => {
                let reason = format!("{reason}. Create a new surface and presenter");
                self.release(reason.clone());
                Err(reason)
            }
        }
    }

    /// Stops presenting while the window is hidden or the host is in the
    /// background. The device and the surface's swap chain stay as they are.
    /// Only the swap chain size is forgotten, so the first `present` after
    /// `resume` configures the swap chain again with the same device.
    pub fn suspend(&mut self) {
        self.state = match std::mem::replace(&mut self.state, State::Failed(String::new())) {
            State::Active(mut gpu) => {
                gpu.configured = None;
                State::Suspended(gpu)
            }
            other => other,
        };
    }

    /// Presents again with the device kept by `suspend`. Fails if that device
    /// was released or wgpu has already reported it lost. A loss that wgpu
    /// reports later fails the next `present`. In both cases, create a new
    /// surface and presenter.
    pub fn resume(&mut self) -> Result<(), String> {
        match std::mem::replace(&mut self.state, State::Failed(String::new())) {
            State::Active(gpu) | State::Suspended(gpu) => {
                let lost = check(&gpu.fault);
                self.state = State::Active(gpu);
                lost.map_err(|error| {
                    let reason = format!("{error}. Create a new surface and presenter");
                    self.release(reason.clone());
                    reason
                })
            }
            State::Failed(reason) => {
                self.state = State::Failed(reason.clone());
                Err(reason)
            }
        }
    }

    /// Drops the device. The presenter cannot present again.
    fn release(&mut self, reason: String) {
        let holds_device = !matches!(self.state, State::Failed(_));
        let _guard = holds_device.then(exclusive);
        self.state = State::Failed(reason);
    }
}

impl Drop for Presenter<'_> {
    fn drop(&mut self) {
        let _guard = exclusive();
        self.state = State::Failed(String::new());
        self.surface = None;
    }
}

enum Failure {
    /// The frame was not shown, but the device and surface remain usable.
    Skip(String),
    /// The presenter cannot present again.
    Fatal(String),
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    fault: Arc<OnceLock<String>>,
    blit: Blit,
    format: wgpu::TextureFormat,
    alpha: wgpu::CompositeAlphaMode,
    max_side: u32,
    configured: Option<(u32, u32)>,
}

/// Call with the exclusive device lock held.
fn open(instance: &wgpu::Instance, surface: &wgpu::Surface<'_>) -> Result<Gpu, String> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: Some(surface),
        ..Default::default()
    }))
    .map_err(|e| format!("No adapter can present to this window: {e}"))?;
    let caps = surface.get_capabilities(&adapter);
    let format = linear_format(&caps.formats).ok_or_else(|| {
        format!(
            "{} offers no Rgba8Unorm or Bgra8Unorm window format, only {:?}",
            adapter.get_info().name,
            caps.formats
        )
    })?;
    let alpha = opaque_alpha(&caps.alpha_modes);
    let (device, queue, fault) = connect(&adapter)?;
    let blit = Blit::new(&device, format);
    check(&fault)?;
    let max_side = device.limits().max_texture_dimension_2d;
    Ok(Gpu {
        device,
        queue,
        fault,
        blit,
        format,
        alpha,
        max_side,
        configured: None,
    })
}

fn connect(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue, Arc<OnceLock<String>>), String> {
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("Window presenter"),
        // The window and frame may be as large as the adapter's textures.
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .map_err(|e| e.to_string())?;
    let fault = watch(&device);
    Ok((device, queue, fault))
}

fn check(fault: &OnceLock<String>) -> Result<(), String> {
    fault.get().map_or(Ok(()), |error| Err(error.clone()))
}

/// The surface's most preferred format that stores frame bytes unchanged. An
/// sRGB format would encode the already encoded bytes a second time.
fn linear_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat::{Bgra8Unorm, Rgba8Unorm};
    formats
        .iter()
        .copied()
        .find(|format| matches!(format, Rgba8Unorm | Bgra8Unorm))
}

/// The shader writes alpha 1, so any mode shows opaque paper. `Opaque` also
/// lets the compositor skip blending the window.
fn opaque_alpha(modes: &[wgpu::CompositeAlphaMode]) -> wgpu::CompositeAlphaMode {
    use wgpu::CompositeAlphaMode::{Auto, Opaque};
    if modes.contains(&Opaque) {
        Opaque
    } else {
        modes.first().copied().unwrap_or(Auto)
    }
}

fn frame_len(width: u32, height: u32) -> Option<usize> {
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(4)?;
    usize::try_from(bytes).ok()
}

impl Gpu {
    fn present(
        &mut self,
        surface: &wgpu::Surface<'_>,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<(), Failure> {
        if width == 0 || height == 0 || width > self.max_side || height > self.max_side {
            return Err(Failure::Skip(format!(
                "Cannot present {width}x{height}. Each side must be 1 to {} pixels",
                self.max_side
            )));
        }
        if frame_len(width, height) != Some(rgba.len()) {
            return Err(Failure::Skip(format!(
                "A {width}x{height} RGBA8 frame cannot have {} bytes",
                rgba.len()
            )));
        }
        // The surface is only ever configured with this device, so configuring
        // never drops a device and needs no exclusive lock.
        let _guard = shared();
        // One retry after an outdated swap chain is rebuilt.
        for _ in 0..2 {
            if self.configured != Some((width, height)) {
                surface.configure(
                    &self.device,
                    &wgpu::SurfaceConfiguration {
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                        format: self.format,
                        width,
                        height,
                        present_mode: wgpu::PresentMode::Fifo,
                        desired_maximum_frame_latency: 2,
                        alpha_mode: self.alpha,
                        view_formats: Vec::new(),
                    },
                );
                check(&self.fault).map_err(Failure::Fatal)?;
                self.configured = Some((width, height));
            }
            self.device
                .poll(wgpu::PollType::Poll)
                .map_err(|e| Failure::Fatal(e.to_string()))?;
            check(&self.fault).map_err(Failure::Fatal)?;
            let texture = match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(texture) => texture,
                // Still shown. The next frame rebuilds the swap chain.
                wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
                    self.configured = None;
                    texture
                }
                wgpu::CurrentSurfaceTexture::Outdated => {
                    self.configured = None;
                    continue;
                }
                wgpu::CurrentSurfaceTexture::Timeout => {
                    return Err(Failure::Skip("Timed out waiting for a window image".into()));
                }
                wgpu::CurrentSurfaceTexture::Occluded => {
                    return Err(Failure::Skip("The window is occluded".into()));
                }
                wgpu::CurrentSurfaceTexture::Lost => {
                    return Err(Failure::Fatal("The window surface was lost".into()));
                }
                wgpu::CurrentSurfaceTexture::Validation => {
                    let error = self.fault.get().cloned();
                    return Err(Failure::Fatal(
                        error.unwrap_or_else(|| "Window image validation failed".into()),
                    ));
                }
            };
            let view = texture.texture.create_view(&Default::default());
            let commands = self
                .blit
                .draw(&self.device, &self.queue, width, height, rgba, &view);
            let index = self.queue.submit([commands]);
            // Dropping an unpresented image discards it.
            check(&self.fault).map_err(Failure::Fatal)?;
            texture.present();
            self.device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(index),
                    timeout: Some(TIMEOUT),
                })
                .map_err(|e| Failure::Fatal(format!("Presenting {width}x{height}: {e}")))?;
            return check(&self.fault).map_err(Failure::Fatal);
        }
        Err(Failure::Skip(format!(
            "The window surface stayed outdated at {width}x{height}"
        )))
    }
}

/// Draws an RGBA8 frame onto a target of the same size. Unorm loads and stores
/// return every byte value unchanged, and the target format orders the channels.
struct Blit {
    pipeline: wgpu::RenderPipeline,
    canvas: Option<(wgpu::Texture, wgpu::BindGroup)>,
}

impl Blit {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Frame presenter"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER)),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Frame presenter"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("cover"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("copy"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            canvas: None,
        }
    }

    fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
        target: &wgpu::TextureView,
    ) -> wgpu::CommandBuffer {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        if self
            .canvas
            .as_ref()
            .is_none_or(|(texture, _)| texture.size() != size)
        {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Frame"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Frame"),
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                }],
            });
            self.canvas = Some((texture, bindings));
        }
        let (texture, bindings) = self.canvas.as_ref().expect("canvas created above");
        // Texture writes, unlike buffer copies, accept tightly packed rows.
        queue.write_texture(
            texture.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            size,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Present frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bindings, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.finish()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use wgpu::{
        CompositeAlphaMode::{Inherit, Opaque, PostMultiplied, PreMultiplied},
        TextureFormat::{
            Bgra8Unorm, Bgra8UnormSrgb, Rgb10a2Unorm, Rgba8Unorm, Rgba8UnormSrgb, Rgba16Float,
        },
    };

    use super::*;

    #[test]
    fn only_linear_eight_bit_formats_in_surface_order() {
        assert_eq!(
            linear_format(&[Bgra8UnormSrgb, Bgra8Unorm, Rgba8Unorm]),
            Some(Bgra8Unorm)
        );
        assert_eq!(
            linear_format(&[Rgba16Float, Rgb10a2Unorm, Rgba8Unorm, Bgra8Unorm]),
            Some(Rgba8Unorm)
        );
        assert_eq!(
            linear_format(&[Bgra8UnormSrgb, Rgba8UnormSrgb, Rgba16Float]),
            None
        );
        assert_eq!(linear_format(&[]), None);
    }

    #[test]
    fn opaque_alpha_when_offered() {
        assert_eq!(opaque_alpha(&[PreMultiplied, Opaque]), Opaque);
        assert_eq!(opaque_alpha(&[Inherit, PostMultiplied]), Inherit);
    }

    #[test]
    fn frames_are_tightly_packed() {
        assert_eq!(frame_len(1, 1), Some(4));
        assert_eq!(frame_len(3, 2), Some(24));
        assert_eq!(frame_len(8192, 2048), Some(8192 * 2048 * 4));
        assert_eq!(frame_len(u32::MAX, u32::MAX), None);
    }

    /// Draws through the presentation pipeline into a texture and reads it back.
    fn shown(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        blit: &mut Blit,
        format: wgpu::TextureFormat,
        (width, height): (u32, u32),
        rgba: &[u8],
    ) -> Vec<u8> {
        let _guard = shared();
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let draw = blit.draw(
            device,
            queue,
            width,
            height,
            rgba,
            &target.create_view(&Default::default()),
        );
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            target.size(),
        );
        queue.submit([draw, encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        readback.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = tx.send(result);
        });
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(TIMEOUT),
            })
            .unwrap();
        rx.try_recv().unwrap().unwrap();
        let mapped = readback.get_mapped_range(..);
        let bytes = mapped
            .chunks_exact(row as usize)
            .flat_map(|padded| &padded[..width as usize * 4])
            .copied()
            .collect();
        drop(mapped);
        bytes
    }

    #[test]
    fn every_byte_reaches_both_channel_orders_with_opaque_alpha() {
        let (device, queue, fault) = {
            let _guard = exclusive();
            let instance =
                wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
                .expect("a native wgpu adapter");
            connect(&adapter).unwrap()
        };
        for format in [Rgba8Unorm, Bgra8Unorm] {
            let mut blit = Blit::new(&device, format);
            // Sizes change like a window resize. 67 px rows need padded readback.
            for size in [(256, 2), (1, 1), (67, 5), (256, 2)] {
                // Channels 0 to 2 each take all 256 values in the first two frames.
                let rgba: Vec<u8> = (0..size.0 * size.1)
                    .flat_map(|i| {
                        let v = i as u8;
                        [
                            v,
                            v.wrapping_mul(7).wrapping_add(3),
                            255 - v,
                            v.wrapping_mul(13),
                        ]
                    })
                    .collect();
                let bytes = shown(&device, &queue, &mut blit, format, size, &rgba);
                check(&fault).unwrap();
                let expected: Vec<u8> = rgba
                    .chunks_exact(4)
                    .flat_map(|p| match format {
                        Bgra8Unorm => [p[2], p[1], p[0], 255],
                        _ => [p[0], p[1], p[2], 255],
                    })
                    .collect();
                assert_eq!(bytes.len(), expected.len());
                if let Some(first) = bytes.iter().zip(&expected).position(|(a, b)| a != b) {
                    panic!(
                        "{format:?} {size:?}: pixel {} channel {} is {}, expected {}",
                        first / 4,
                        first % 4,
                        bytes[first],
                        expected[first]
                    );
                }
            }
        }
        let _guard = exclusive();
        drop((device, queue));
    }
}

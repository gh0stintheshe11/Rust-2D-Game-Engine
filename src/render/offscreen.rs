//! Drawing egui frames without a window: offscreen, with egui-wgpu, the way
//! eframe draws them, paint callbacks (the GPU renderer) included, on
//! whatever GPU wgpu finds (a software one, like llvmpipe or WARP, does).
//! Tests use it to see what the editor and games look like.

use eframe::egui_wgpu::{self, ScreenDescriptor};
use eframe::wgpu;

use super::gpu::{GpuTarget, ready};

/// The format frames are drawn in: like a window's surface, colors
/// gamma-encoded.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Draws egui frames into images.
pub struct Offscreen {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: egui_wgpu::Renderer,
    /// The GPU's name and backend, as wgpu tells them.
    pub adapter: String,
}

impl Offscreen {
    /// One drawing on the first GPU wgpu finds; `None` without one.
    pub fn new() -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            ready(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))?.ok()?;
        let info = adapter.get_info();
        let (device, queue) =
            ready(adapter.request_device(&wgpu::DeviceDescriptor::default()))?.ok()?;
        let renderer =
            egui_wgpu::Renderer::new(&device, FORMAT, egui_wgpu::RendererOptions::default());
        Some(Self {
            device,
            queue,
            renderer,
            adapter: format!("{} ({:?})", info.name, info.backend),
        })
    }

    /// What render engines drawing into these frames are given
    /// (`RenderEngine::set_gpu`).
    pub fn target(&self) -> GpuTarget {
        GpuTarget::new(FORMAT)
    }

    /// Draw a frame `ctx` made (`output`, its textures taken in first) into
    /// an image `size` pixels big, over black.
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        mut output: egui::FullOutput,
        size: [u32; 2],
    ) -> image::RgbaImage {
        let (device, queue) = (&self.device, &self.queue);
        let [width, height] = size.map(|side| side.max(1));
        let pixels_per_point = output.pixels_per_point;
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                self.renderer.update_texture(device, queue, *id, delta);
            }
        }
        let primitives = ctx.tessellate(output.shapes, pixels_per_point);
        let screen = ScreenDescriptor {
            size_in_pixels: [width, height],
            pixels_per_point,
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut commands =
            self.renderer
                .update_buffers(device, queue, &mut encoder, &primitives, &screen);
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen frame"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("offscreen egui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            self.renderer.render(&mut pass, &primitives, &screen);
        }
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("offscreen readback"),
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            extent,
        );
        commands.push(encoder.finish());
        queue.submit(commands);
        for id in &output.textures_delta.free {
            self.renderer.free_texture(id);
        }
        // Taken in: egui checks that a frame's textures were
        output.textures_delta.clear();
        readback.map_async(wgpu::MapMode::Read, .., |_| {});
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let mut image = image::RgbaImage::new(width, height);
        if let Ok(bytes) = readback.get_mapped_range(..) {
            for (y, line) in bytes.chunks(row as usize).take(height as usize).enumerate() {
                let (pixels, _) = line[..(width * 4) as usize].as_chunks::<4>();
                for (x, pixel) in pixels.iter().enumerate() {
                    image.put_pixel(x as u32, y as u32, image::Rgba(*pixel));
                }
            }
        }
        image
    }
}

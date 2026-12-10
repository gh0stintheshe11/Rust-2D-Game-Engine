//! The GPU renderer: a scene's sprites drawn with wgpu into a target of
//! their own (with blend modes and the game's shaders), lit by 2D lights,
//! post-processed, and the result drawn into egui's frame through an
//! egui-wgpu paint callback.
//!
//! The render engine builds a [`GpuFrame`] on the CPU each frame (sprite
//! instances in batches, lights, passes, and the textures and shaders the
//! GPU doesn't have yet); the callback's `prepare` uploads those and draws
//! the frame offscreen, and its `paint` draws the result where the scene
//! shows. What lives on the GPU is kept in egui-wgpu's callback resources,
//! shared by every render engine painting in the window.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use bytemuck::{Pod, Zeroable};
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;
use uuid::Uuid;

use super::effects::{BlendMode, Light, PostEffect};
use super::shaders;
use super::{RenderEngine, SceneDraw};
use crate::fast_hash::{FastMap, FastSet};
use crate::logger::LOGGER;

/// The format sprites, lights and passes draw in: colors past 1 (lit
/// brightly) survive until the frame is drawn into egui's target.
const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The format of the game's images on the GPU: as egui keeps them, colors
/// gamma-encoded, premultiplied by alpha.
const IMAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Bytes between the uniforms of a frame's passes (the most a GPU may ask
/// uniform offsets to be aligned to).
const PASS_STRIDE: u64 = 256;

/// Most passes over the whole frame in a frame.
const MAX_PASSES: usize = 32;

/// How often a game's shader files are checked for changes.
const SHADER_CHECK_INTERVAL: Duration = Duration::from_millis(500);

/// egui's wgpu target, which the frame is drawn into at the end: what its
/// render pass is like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GpuTarget {
    /// The format of the window's surface
    /// (`egui_wgpu::RenderState::target_format`).
    pub format: wgpu::TextureFormat,
    /// Its multisampling (eframe's `NativeOptions::multisampling`; 1 off).
    pub samples: u32,
    /// Its depth buffer's format (from `NativeOptions::depth_buffer`).
    pub depth: Option<wgpu::TextureFormat>,
}

impl GpuTarget {
    /// The target of a window eframe made with wgpu and its default
    /// multisampling (off) and depth buffer (none), as the editor's and
    /// exported games' are.
    pub fn of(creation: &eframe::CreationContext<'_>) -> Option<Self> {
        creation
            .wgpu_render_state
            .as_ref()
            .map(|state| Self::new(state.target_format))
    }

    /// A target of this format, without multisampling or a depth buffer.
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            format,
            samples: 1,
            depth: None,
        }
    }
}

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

/// What a render engine knows of the GPU renderer it draws with.
#[derive(Clone, Debug)]
pub(crate) struct GpuState {
    target: GpuTarget,
    /// Tells this engine's frames from other engines' in the same window
    owner: u64,
    /// Textures the GPU has
    pub(crate) sent: FastSet<Uuid>,
    /// The game's shader files, by path and whether they're post shaders
    shaders: HashMap<(Arc<Path>, bool), ShaderFile>,
    next_shader: u32,
}

#[derive(Clone, Debug)]
struct ShaderFile {
    id: u32,
    modified: Option<SystemTime>,
    checked: Option<Instant>,
    /// It was valid when last read: the GPU has it
    ready: bool,
}

impl GpuState {
    pub(crate) fn new(target: GpuTarget) -> Self {
        Self {
            target,
            owner: NEXT_OWNER.fetch_add(1, Ordering::Relaxed),
            sent: FastSet::default(),
            shaders: HashMap::new(),
            next_shader: 1,
        }
    }

    /// The GPU's id of a game's shader file, read (again) when it's new or
    /// changed, and sent in `uploads`: `None` while it's invalid (reported
    /// once per change) or missing, the sprite or frame then drawn without it.
    fn shader(
        &mut self,
        path: &Arc<Path>,
        post: bool,
        uploads: &mut Vec<ShaderUpload>,
    ) -> Option<u32> {
        let now = Instant::now();
        let next_shader = &mut self.next_shader;
        let file = self
            .shaders
            .entry((Arc::clone(path), post))
            .or_insert_with(|| {
                let id = *next_shader;
                *next_shader += 1;
                ShaderFile {
                    id,
                    modified: None,
                    checked: None,
                    ready: false,
                }
            });
        let due = file
            .checked
            .is_none_or(|checked| now.duration_since(checked) >= SHADER_CHECK_INTERVAL);
        if due {
            let first = file.checked.is_none();
            file.checked = Some(now);
            let modified = std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok();
            if first || modified != file.modified {
                file.modified = modified;
                let name = path.display().to_string();
                let source = std::fs::read_to_string(path)
                    .map_err(|error| format!("{}: {}", name, error))
                    .and_then(|code| {
                        if post {
                            shaders::custom_post_shader(&code, &name)
                        } else {
                            shaders::custom_sprite_shader(&code, &name)
                        }
                    });
                file.ready = match source {
                    Ok(source) => {
                        uploads.push(ShaderUpload {
                            id: file.id,
                            post,
                            source,
                            label: name,
                        });
                        true
                    }
                    Err(error) => {
                        LOGGER.error(format!("Shader not used: {}", error));
                        false
                    }
                };
            }
        }
        file.ready.then_some(file.id)
    }
}

/// A sprite (or tile, or particle) as the GPU draws it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct SpriteInstance {
    /// In points from the target's top-left corner
    center: [f32; 2],
    size: [f32; 2],
    /// cos and sin of its rotation
    rotation: [f32; 2],
    uv_min: [f32; 2],
    uv_max: [f32; 2],
    /// Premultiplied alpha
    color: [f32; 4],
    params: [f32; 4],
}

const SPRITE_ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Float32x2,
    1 => Float32x2,
    2 => Float32x2,
    3 => Float32x2,
    4 => Float32x2,
    5 => Float32x4,
    6 => Float32x4,
];

/// A corner of a triangle a light is drawn over: of its square, or of a
/// fan over the outline of what it reaches (see [`Light::outline`]).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct LightVertex {
    position: [f32; 2],
    center: [f32; 2],
    radius: f32,
    color: [f32; 3],
}

const LIGHT_ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x2,
    1 => Float32x2,
    2 => Float32,
    3 => Float32x3,
];

/// Append the triangles a light is drawn over, `offset` from its viewport
/// to the target: its square, or a fan from its center over the outline of
/// what it reaches.
fn light_triangles(vertices: &mut Vec<LightVertex>, light: &Light, offset: [f32; 2]) {
    let at = |point: (f32, f32)| [point.0 + offset[0], point.1 + offset[1]];
    let center = at(light.center);
    let vertex = |position| LightVertex {
        position,
        center,
        radius: light.radius,
        color: light.color,
    };
    match &light.outline {
        None => {
            let r = light.radius;
            let corners =
                [(-r, -r), (r, -r), (r, r), (-r, r)].map(|(x, y)| [center[0] + x, center[1] + y]);
            vertices.extend([0, 1, 2, 0, 2, 3].map(|index| vertex(corners[index])));
        }
        Some(outline) => {
            for (index, &corner) in outline.iter().enumerate() {
                let next = outline[(index + 1) % outline.len()];
                vertices.extend([vertex(center), vertex(at(corner)), vertex(at(next))]);
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Globals {
    size: [f32; 2],
    time: f32,
    padding: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct PassUniform {
    params: [f32; 4],
    resolution: [f32; 2],
    time: f32,
    padding: f32,
}

/// Instances drawn alike, one after another.
#[derive(Clone, Debug, PartialEq)]
struct Batch {
    texture: Uuid,
    blend: BlendMode,
    /// A game's shader (its GPU id), or the engine's
    shader: Option<u32>,
    instances: Range<u32>,
}

/// A step of post-processing, as the GPU does it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pass {
    /// Pixels this many points wide
    Pixelate(f32),
    Bloom {
        strength: f32,
        threshold: f32,
    },
    Adjust([f32; 3]),
    Shader {
        id: u32,
        params: [f32; 4],
    },
    Vignette(f32),
}

/// An image for the GPU: premultiplied RGBA.
struct TextureUpload {
    id: Uuid,
    size: (u32, u32),
    pixels: Vec<u8>,
}

/// A game's shader for the GPU, checked.
struct ShaderUpload {
    id: u32,
    post: bool,
    source: String,
    label: String,
}

/// A frame for the GPU renderer to draw.
pub(crate) struct GpuFrame {
    owner: u64,
    target: GpuTarget,
    /// The target's size in points (the scene's place on screen)
    size: [f32; 2],
    time: f32,
    nearest: bool,
    instances: Vec<SpriteInstance>,
    batches: Vec<Batch>,
    ambient: Option<[f32; 3]>,
    lights: Vec<LightVertex>,
    passes: Vec<Pass>,
    textures: Vec<TextureUpload>,
    shaders: Vec<ShaderUpload>,
}

/// An image's pixels premultiplied by alpha.
fn premultiplied(rgba: &[u8]) -> Vec<u8> {
    let multiply = |channel: u8, alpha: u8| ((channel as u16 * alpha as u16 + 127) / 255) as u8;
    let (pixels, _) = rgba.as_chunks::<4>();
    pixels
        .iter()
        .flat_map(|&[red, green, blue, alpha]| {
            [
                multiply(red, alpha),
                multiply(green, alpha),
                multiply(blue, alpha),
                alpha,
            ]
        })
        .collect()
}

fn color(color: egui::Color32) -> [f32; 4] {
    color.to_array().map(|channel| channel as f32 / 255.0)
}

impl RenderEngine {
    /// What the GPU renderer draws for `draw`, and what it needs first.
    pub(super) fn gpu_frame(&mut self, gpu: &mut GpuState, draw: &SceneDraw<'_>) -> GpuFrame {
        let offset = draw.clip.min.to_vec2();
        let mut frame = GpuFrame {
            owner: gpu.owner,
            target: gpu.target,
            size: [draw.clip.width(), draw.clip.height()],
            time: draw.time,
            nearest: self.pixel_art(),
            instances: Vec::with_capacity(draw.queue.len()),
            batches: Vec::new(),
            ambient: None,
            lights: Vec::new(),
            passes: Vec::new(),
            textures: Vec::new(),
            shaders: Vec::new(),
        };
        for entry in draw.queue {
            if entry.quads.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            if !gpu.sent.contains(&entry.texture_id) {
                let Some(info) = self.texture_cache.get(&entry.texture_id) else {
                    continue;
                };
                frame.textures.push(TextureUpload {
                    id: entry.texture_id,
                    size: info.dimensions,
                    pixels: premultiplied(&info.data),
                });
                gpu.sent.insert(entry.texture_id);
            }
            let (shader, params) = match &entry.shader {
                Some(shader) => (
                    gpu.shader(&shader.path, false, &mut frame.shaders),
                    shader.params,
                ),
                None => (None, [0.0; 4]),
            };
            let first = frame.instances.len() as u32;
            let mut push =
                |rect: egui::Rect, uv: egui::Rect, tint: egui::Color32, rotation: f32| {
                    let center = rect.center() - offset;
                    let (sin, cos) = rotation.sin_cos();
                    frame.instances.push(SpriteInstance {
                        center: [center.x, center.y],
                        size: [rect.width(), rect.height()],
                        rotation: [cos, sin],
                        uv_min: [uv.min.x, uv.min.y],
                        uv_max: [uv.max.x, uv.max.y],
                        color: color(tint),
                        params,
                    });
                };
            match &entry.quads {
                None => push(
                    entry.screen_rect(draw.origin),
                    entry.uv,
                    entry.tint,
                    entry.rotation,
                ),
                Some(quads) => {
                    for quad in quads {
                        let rect = quad.rect.translate(draw.origin.to_vec2());
                        push(rect, quad.uv, quad.color, 0.0);
                    }
                }
            }
            let instances = first..frame.instances.len() as u32;
            match frame.batches.last_mut() {
                Some(batch)
                    if batch.texture == entry.texture_id
                        && batch.blend == entry.blend
                        && batch.shader == shader
                        && batch.instances.end == instances.start =>
                {
                    batch.instances.end = instances.end;
                }
                _ => frame.batches.push(Batch {
                    texture: entry.texture_id,
                    blend: entry.blend,
                    shader,
                    instances,
                }),
            }
        }
        if let Some(lighting) = &draw.effects.lighting {
            frame.ambient = Some(lighting.ambient);
            let offset = [
                draw.origin.x - draw.clip.min.x,
                draw.origin.y - draw.clip.min.y,
            ];
            for light in &lighting.lights {
                light_triangles(&mut frame.lights, light, offset);
            }
        }
        for effect in &draw.effects.post {
            let pass = match effect {
                PostEffect::Pixelate { size } => Pass::Pixelate(size * draw.frame_scale),
                PostEffect::Bloom {
                    strength,
                    threshold,
                } => Pass::Bloom {
                    strength: *strength,
                    threshold: *threshold,
                },
                PostEffect::Color {
                    brightness,
                    contrast,
                    saturation,
                } => Pass::Adjust([*brightness, *contrast, *saturation]),
                PostEffect::Shader { path, params } => {
                    match gpu.shader(path, true, &mut frame.shaders) {
                        Some(id) => Pass::Shader {
                            id,
                            params: *params,
                        },
                        None => continue,
                    }
                }
                PostEffect::Vignette { strength } => Pass::Vignette(*strength),
            };
            frame.passes.push(pass);
        }
        frame
    }

    /// Paint with the GPU renderer: the frame goes to egui as a paint
    /// callback over `draw.clip`.
    pub(super) fn paint_on_gpu(&mut self, painter: &egui::Painter, draw: &SceneDraw<'_>) -> bool {
        let Some(mut gpu) = self.gpu.take() else {
            return false;
        };
        let frame = self.gpu_frame(&mut gpu, draw);
        self.gpu = Some(gpu);
        painter.add(egui_wgpu::Callback::new_paint_callback(
            draw.clip,
            FrameCallback(frame),
        ));
        true
    }
}

/// A frame for egui-wgpu to have drawn.
struct FrameCallback(GpuFrame);

impl CallbackTrait for FrameCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if !resources.contains::<GpuRenderer>() {
            resources.insert(GpuRenderer::new(device));
        }
        if let Some(renderer) = resources.get_mut::<GpuRenderer>() {
            renderer.prepare(device, queue, encoder, &self.0, screen.pixels_per_point);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        if let Some(renderer) = resources.get::<GpuRenderer>() {
            renderer.paint(pass, &self.0);
        }
    }
}

/// The value of a future that's ready at once (wgpu's on native backends).
pub(super) fn ready<F: std::future::Future>(future: F) -> Option<F::Output> {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    match future.as_mut().poll(&mut context) {
        std::task::Poll::Ready(output) => Some(output),
        std::task::Poll::Pending => None,
    }
}

/// Make something with wgpu, its validation errors caught instead of
/// panicking (the game's shaders): `None` and the error reported then.
fn caught<T>(device: &wgpu::Device, what: &str, make: impl FnOnce() -> T) -> Option<T> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let made = make();
    match ready(scope.pop()).flatten() {
        Some(error) => {
            LOGGER.error(format!("{} not used: {}", what, error));
            None
        }
        None => Some(made),
    }
}

/// A texture drawn into and read from.
struct Target {
    size: (u32, u32),
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Target {
    fn new(device: &wgpu::Device, size: (u32, u32), label: &str) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TARGET_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            size,
            _texture: texture,
            view,
        }
    }

    /// The target in `slot`, made (again) unless it's there at `size`.
    fn ensure<'a>(
        slot: &'a mut Option<Target>,
        device: &wgpu::Device,
        size: (u32, u32),
        label: &str,
    ) -> &'a Target {
        if slot.as_ref().is_some_and(|target| target.size != size) {
            *slot = None;
        }
        slot.get_or_insert_with(|| Target::new(device, size, label))
    }
}

/// What a render engine's frames use on the GPU from frame to frame.
struct View {
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    lights: wgpu::Buffer,
    passes: wgpu::Buffer,
    scene: Option<Target>,
    light_map: Option<Target>,
    ping: Option<Target>,
    pong: Option<Target>,
    half: [Option<Target>; 2],
    /// The frame drawn, for `paint`
    output: Option<wgpu::BindGroup>,
}

fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Write `data` into `buffer`, made bigger first when it doesn't fit.
fn fill(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer_: &mut wgpu::Buffer,
    data: &[u8],
    label: &str,
) {
    if data.is_empty() {
        return;
    }
    let needed = data.len() as u64;
    if buffer_.size() < needed {
        *buffer_ = buffer(
            device,
            label,
            needed.next_power_of_two(),
            wgpu::BufferUsages::VERTEX,
        );
    }
    queue.write_buffer(buffer_, 0, data);
}

/// An image of the game on the GPU, bound with either sampler.
struct GpuTexture {
    _texture: wgpu::Texture,
    smooth: wgpu::BindGroup,
    nearest: wgpu::BindGroup,
}

/// A game's sprite shader on the GPU: its pipelines, by blend mode, made as
/// they're needed (`None` inside: that one couldn't be made).
struct CustomSprite {
    module: wgpu::ShaderModule,
    pipelines: [Option<Option<wgpu::RenderPipeline>>; 4],
}

/// Everything the GPU renderer keeps on the GPU, in egui-wgpu's callback
/// resources.
struct GpuRenderer {
    globals_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    screen_layout: wgpu::BindGroupLayout,
    sprite_layout: wgpu::PipelineLayout,
    screen_pipeline_layout: wgpu::PipelineLayout,
    screen_module: wgpu::ShaderModule,
    /// By blend mode
    sprites: [wgpu::RenderPipeline; 4],
    light: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    pixelate: wgpu::RenderPipeline,
    bright: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    bloom: wgpu::RenderPipeline,
    adjust: wgpu::RenderPipeline,
    vignette: wgpu::RenderPipeline,
    /// Into egui's target, by what its pass is like
    blits: HashMap<GpuTarget, wgpu::RenderPipeline>,
    smooth: wgpu::Sampler,
    nearest: wgpu::Sampler,
    textures: FastMap<Uuid, GpuTexture>,
    custom_sprites: HashMap<u32, CustomSprite>,
    custom_posts: HashMap<u32, wgpu::RenderPipeline>,
    views: HashMap<u64, View>,
}

fn blend_state(mode: BlendMode) -> wgpu::BlendState {
    use wgpu::{BlendComponent, BlendFactor, BlendOperation};
    let component = |src_factor, dst_factor| BlendComponent {
        src_factor,
        dst_factor,
        operation: BlendOperation::Add,
    };
    let over = component(BlendFactor::One, BlendFactor::OneMinusSrcAlpha);
    let (color, alpha) = match mode {
        BlendMode::Alpha => (over, over),
        // Light added; what's under keeps its opacity
        BlendMode::Add => (
            component(BlendFactor::One, BlendFactor::One),
            component(BlendFactor::Zero, BlendFactor::One),
        ),
        BlendMode::Multiply => (
            component(BlendFactor::Dst, BlendFactor::OneMinusSrcAlpha),
            over,
        ),
        BlendMode::Screen => (component(BlendFactor::One, BlendFactor::OneMinusSrc), over),
    };
    wgpu::BlendState { color, alpha }
}

#[allow(clippy::too_many_arguments)]
fn pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    vertex: &str,
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
    fragment: &str,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

const SPRITE_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
    [Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<SpriteInstance>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &SPRITE_ATTRIBUTES,
    })];

const LIGHT_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
    [Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<LightVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &LIGHT_ATTRIBUTES,
    })];

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn sampler(device: &wgpu::Device, filter: wgpu::FilterMode) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("game sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: filter,
        min_filter: filter,
        ..Default::default()
    })
}

/// A render pass drawing into `view`, cleared to `clear` first.
fn begin_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
    clear: wgpu::Color,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// What the passes over a frame share: where their uniforms go, one after
/// another.
struct Passes<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    uniforms: &'a wgpu::Buffer,
    time: f32,
    used: usize,
}

impl GpuRenderer {
    fn new(device: &wgpu::Device) -> Self {
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("game globals"),
            entries: &[uniform_entry(
                0,
                wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            )],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("game image"),
            entries: &[texture_entry(0), sampler_entry(1)],
        });
        let screen_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("game pass"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                sampler_entry(2),
                uniform_entry(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let sprite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("game sprites"),
            bind_group_layouts: &[Some(&globals_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let light_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("game lights"),
            bind_group_layouts: &[Some(&globals_layout)],
            immediate_size: 0,
        });
        let screen_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("game passes"),
                bind_group_layouts: &[Some(&screen_layout)],
                immediate_size: 0,
            });
        let module = |label: &str, source: String| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let sprite_module = module("game sprite shader", shaders::sprite_shader());
        let light_module = module("game light shader", shaders::LIGHT_SHADER.to_string());
        let screen_module = module("game pass shader", shaders::screen_shader());
        let sprites = [
            BlendMode::Alpha,
            BlendMode::Add,
            BlendMode::Multiply,
            BlendMode::Screen,
        ]
        .map(|mode| {
            pipeline(
                device,
                "game sprites",
                &sprite_layout,
                &sprite_module,
                "engine_vertex",
                &SPRITE_BUFFERS,
                "engine_fragment",
                TARGET_FORMAT,
                Some(blend_state(mode)),
            )
        });
        let light = pipeline(
            device,
            "game lights",
            &light_layout,
            &light_module,
            "light_vertex",
            &LIGHT_BUFFERS,
            "light_fragment",
            TARGET_FORMAT,
            Some(blend_state(BlendMode::Add)),
        );
        let pass = |fragment: &str| {
            pipeline(
                device,
                fragment,
                &screen_pipeline_layout,
                &screen_module,
                "screen_vertex",
                &[],
                fragment,
                TARGET_FORMAT,
                None,
            )
        };
        Self {
            composite: pass("composite"),
            pixelate: pass("pixelate"),
            bright: pass("bright"),
            blur: pass("blur"),
            bloom: pass("bloom"),
            adjust: pass("adjust"),
            vignette: pass("vignette"),
            sprites,
            light,
            blits: HashMap::new(),
            smooth: sampler(device, wgpu::FilterMode::Linear),
            nearest: sampler(device, wgpu::FilterMode::Nearest),
            textures: FastMap::default(),
            custom_sprites: HashMap::new(),
            custom_posts: HashMap::new(),
            views: HashMap::new(),
            globals_layout,
            texture_layout,
            screen_layout,
            sprite_layout,
            screen_pipeline_layout,
            screen_module,
        }
    }

    /// Take in a frame's new images and shaders.
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &GpuFrame) {
        let max_side = device.limits().max_texture_dimension_2d;
        for upload in &frame.textures {
            let (width, height) = upload.size;
            if width == 0 || height == 0 || upload.pixels.len() != (width * height * 4) as usize {
                continue;
            }
            // Images bigger than the GPU takes are made smaller
            let (pixels, (width, height)) = if width > max_side || height > max_side {
                let Some(image) = image::RgbaImage::from_raw(width, height, upload.pixels.clone())
                else {
                    continue;
                };
                let smaller = image::DynamicImage::ImageRgba8(image)
                    .resize(max_side, max_side, image::imageops::FilterType::Triangle)
                    .to_rgba8();
                let size = smaller.dimensions();
                (smaller.into_raw(), size)
            } else {
                (upload.pixels.clone(), (width, height))
            };
            let size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("game image"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: IMAGE_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * width),
                    rows_per_image: Some(height),
                },
                size,
            );
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let group = |sampler: &wgpu::Sampler| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("game image"),
                    layout: &self.texture_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                })
            };
            let texture = GpuTexture {
                smooth: group(&self.smooth),
                nearest: group(&self.nearest),
                _texture: texture,
            };
            self.textures.insert(upload.id, texture);
        }
        for shader in &frame.shaders {
            let what = format!("Shader {}", shader.label);
            let module = caught(device, &what, || {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(&shader.label),
                    source: wgpu::ShaderSource::Wgsl(shader.source.as_str().into()),
                })
            });
            if shader.post {
                self.custom_posts.remove(&shader.id);
                let pipeline = module.and_then(|module| {
                    caught(device, &what, || {
                        pipeline(
                            device,
                            &shader.label,
                            &self.screen_pipeline_layout,
                            &module,
                            "screen_vertex",
                            &[],
                            "engine_post",
                            TARGET_FORMAT,
                            None,
                        )
                    })
                });
                if let Some(pipeline) = pipeline {
                    self.custom_posts.insert(shader.id, pipeline);
                }
            } else {
                self.custom_sprites.remove(&shader.id);
                if let Some(module) = module {
                    self.custom_sprites.insert(
                        shader.id,
                        CustomSprite {
                            module,
                            pipelines: [None, None, None, None],
                        },
                    );
                }
            }
        }
    }

    /// Make the pipelines of the game's sprite shaders a frame draws with.
    fn custom_pipelines(&mut self, device: &wgpu::Device, frame: &GpuFrame) {
        for batch in &frame.batches {
            let Some(id) = batch.shader else {
                continue;
            };
            let Some(custom) = self.custom_sprites.get_mut(&id) else {
                continue;
            };
            let slot = &mut custom.pipelines[batch.blend as usize];
            if slot.is_none() {
                let module = &custom.module;
                let layout = &self.sprite_layout;
                *slot = Some(caught(device, "Sprite shader", || {
                    pipeline(
                        device,
                        "game sprite shader",
                        layout,
                        module,
                        "engine_vertex",
                        &SPRITE_BUFFERS,
                        "engine_fragment",
                        TARGET_FORMAT,
                        Some(blend_state(batch.blend)),
                    )
                }));
            }
        }
    }

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &GpuFrame,
        pixels_per_point: f32,
    ) {
        self.upload(device, queue, frame);
        self.custom_pipelines(device, frame);
        if !self.blits.contains_key(&frame.target) {
            let target = frame.target;
            let fragment = if target.format.is_srgb() {
                "blit_linear"
            } else {
                "blit_gamma"
            };
            let blit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("game frame"),
                layout: Some(&self.screen_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.screen_module,
                    entry_point: Some("screen_vertex"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                // egui's pass, as it is
                depth_stencil: target.depth.map(|format| wgpu::DepthStencilState {
                    format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: target.samples.max(1),
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &self.screen_module,
                    entry_point: Some(fragment),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target.format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
            self.blits.insert(target, blit);
        }
        let max_side = device.limits().max_texture_dimension_2d;
        let pixels = |points: f32| ((points * pixels_per_point).round() as u32).clamp(1, max_side);
        let size = (pixels(frame.size[0]), pixels(frame.size[1]));
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));

        let mut view = match self.views.remove(&frame.owner) {
            Some(view) => view,
            None => {
                let usage = wgpu::BufferUsages::UNIFORM;
                let globals = buffer(device, "game globals", 16, usage);
                let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("game globals"),
                    layout: &self.globals_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: globals.as_entire_binding(),
                    }],
                });
                View {
                    globals,
                    globals_group,
                    instances: buffer(device, "game sprites", 1 << 16, wgpu::BufferUsages::VERTEX),
                    lights: buffer(device, "game lights", 1 << 12, wgpu::BufferUsages::VERTEX),
                    passes: buffer(
                        device,
                        "game passes",
                        PASS_STRIDE * MAX_PASSES as u64,
                        usage,
                    ),
                    scene: None,
                    light_map: None,
                    ping: None,
                    pong: None,
                    half: [None, None],
                    output: None,
                }
            }
        };
        queue.write_buffer(
            &view.globals,
            0,
            bytemuck::bytes_of(&Globals {
                size: frame.size,
                time: frame.time,
                padding: 0.0,
            }),
        );
        fill(
            device,
            queue,
            &mut view.instances,
            bytemuck::cast_slice(&frame.instances),
            "game sprites",
        );
        fill(
            device,
            queue,
            &mut view.lights,
            bytemuck::cast_slice(&frame.lights),
            "game lights",
        );
        // The targets this frame takes
        let lit = frame.ambient.is_some();
        let passing = lit || !frame.passes.is_empty();
        let blooming = frame
            .passes
            .iter()
            .any(|pass| matches!(pass, Pass::Bloom { .. }));
        Target::ensure(&mut view.scene, device, size, "game scene");
        if lit {
            Target::ensure(&mut view.light_map, device, size, "game light map");
        }
        if passing {
            Target::ensure(&mut view.ping, device, size, "game ping");
            Target::ensure(&mut view.pong, device, size, "game pong");
        }
        if blooming {
            for target in &mut view.half {
                Target::ensure(target, device, half, "game bloom");
            }
        }

        self.draw(
            device,
            queue,
            encoder,
            frame,
            &mut view,
            size,
            half,
            pixels_per_point,
        );
        self.views.insert(frame.owner, view);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &GpuFrame,
        view: &mut View,
        size: (u32, u32),
        half: (u32, u32),
        pixels_per_point: f32,
    ) {
        let Some(scene) = &view.scene else {
            return;
        };
        {
            let mut pass = begin_pass(
                encoder,
                "game sprites",
                &scene.view,
                wgpu::Color::TRANSPARENT,
            );
            pass.set_bind_group(0, &view.globals_group, &[]);
            if !frame.instances.is_empty() {
                pass.set_vertex_buffer(0, view.instances.slice(..));
            }
            for batch in &frame.batches {
                let Some(texture) = self.textures.get(&batch.texture) else {
                    continue;
                };
                let custom = batch
                    .shader
                    .and_then(|id| self.custom_sprites.get(&id))
                    .and_then(|custom| custom.pipelines[batch.blend as usize].as_ref())
                    .and_then(Option::as_ref);
                pass.set_pipeline(custom.unwrap_or(&self.sprites[batch.blend as usize]));
                let group = if frame.nearest {
                    &texture.nearest
                } else {
                    &texture.smooth
                };
                pass.set_bind_group(1, group, &[]);
                pass.draw(0..6, batch.instances.clone());
            }
        }

        let mut passes = Passes {
            device,
            queue,
            uniforms: &view.passes,
            time: frame.time,
            used: 0,
        };
        let mut current = &scene.view;
        let (Some(ping), Some(pong)) = (&view.ping, &view.pong) else {
            view.output = Some(self.screen_group(device, current, current, &view.passes, 0));
            return;
        };
        // Each pass draws into the one of the two targets it isn't reading
        let mut use_ping = true;
        let mut next = || {
            let target = if use_ping { &ping.view } else { &pong.view };
            use_ping = !use_ping;
            target
        };
        if let (Some(ambient), Some(light_map)) = (frame.ambient, &view.light_map) {
            {
                let [r, g, b] = ambient.map(f64::from);
                let clear = wgpu::Color { r, g, b, a: 1.0 };
                let mut pass = begin_pass(encoder, "game lights", &light_map.view, clear);
                if !frame.lights.is_empty() {
                    pass.set_pipeline(&self.light);
                    pass.set_bind_group(0, &view.globals_group, &[]);
                    pass.set_vertex_buffer(0, view.lights.slice(..));
                    pass.draw(0..frame.lights.len() as u32, 0..1);
                }
            }
            let output = next();
            let inputs = (current, &light_map.view);
            self.pass_over(
                &mut passes,
                encoder,
                &self.composite,
                inputs,
                output,
                [0.0; 4],
                size,
            );
            current = output;
        }
        for effect in &frame.passes {
            let (pipeline, params) = match *effect {
                Pass::Pixelate(points) => {
                    let width = points * pixels_per_point;
                    if width < 1.0 {
                        continue;
                    }
                    (&self.pixelate, [width, 0.0, 0.0, 0.0])
                }
                Pass::Bloom {
                    strength,
                    threshold,
                } => {
                    let (Some(a), Some(b)) = (&view.half[0], &view.half[1]) else {
                        continue;
                    };
                    let bright = [threshold, 0.0, 0.0, 0.0];
                    self.pass_over(
                        &mut passes,
                        encoder,
                        &self.bright,
                        (current, current),
                        &a.view,
                        bright,
                        half,
                    );
                    let across = [1.0, 0.0, 0.0, 0.0];
                    self.pass_over(
                        &mut passes,
                        encoder,
                        &self.blur,
                        (&a.view, &a.view),
                        &b.view,
                        across,
                        half,
                    );
                    let down = [0.0, 1.0, 0.0, 0.0];
                    self.pass_over(
                        &mut passes,
                        encoder,
                        &self.blur,
                        (&b.view, &b.view),
                        &a.view,
                        down,
                        half,
                    );
                    let output = next();
                    let glow = [strength, 0.0, 0.0, 0.0];
                    self.pass_over(
                        &mut passes,
                        encoder,
                        &self.bloom,
                        (current, &a.view),
                        output,
                        glow,
                        size,
                    );
                    current = output;
                    continue;
                }
                Pass::Adjust([brightness, contrast, saturation]) => {
                    (&self.adjust, [brightness, contrast, saturation, 0.0])
                }
                Pass::Shader { id, params } => match self.custom_posts.get(&id) {
                    Some(pipeline) => (pipeline, params),
                    None => continue,
                },
                Pass::Vignette(strength) => (&self.vignette, [strength, 0.0, 0.0, 0.0]),
            };
            let output = next();
            self.pass_over(
                &mut passes,
                encoder,
                pipeline,
                (current, current),
                output,
                params,
                size,
            );
            current = output;
        }
        view.output = Some(self.screen_group(device, current, current, &view.passes, 0));
    }

    /// A pass over the whole frame: `pipeline` reads `inputs` (the frame
    /// and another texture) into `output`, given `params`.
    #[allow(clippy::too_many_arguments)]
    fn pass_over(
        &self,
        passes: &mut Passes<'_>,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        inputs: (&wgpu::TextureView, &wgpu::TextureView),
        output: &wgpu::TextureView,
        params: [f32; 4],
        resolution: (u32, u32),
    ) {
        if passes.used >= MAX_PASSES {
            return;
        }
        let offset = passes.used as u64 * PASS_STRIDE;
        passes.used += 1;
        let uniform = PassUniform {
            params,
            resolution: [resolution.0 as f32, resolution.1 as f32],
            time: passes.time,
            padding: 0.0,
        };
        passes
            .queue
            .write_buffer(passes.uniforms, offset, bytemuck::bytes_of(&uniform));
        let group = self.screen_group(passes.device, inputs.0, inputs.1, passes.uniforms, offset);
        let mut pass = begin_pass(encoder, "game pass", output, wgpu::Color::TRANSPARENT);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The bind group of a pass over the frame: its inputs, and its uniform
    /// at `offset` in `passes`.
    fn screen_group(
        &self,
        device: &wgpu::Device,
        input: &wgpu::TextureView,
        other: &wgpu::TextureView,
        passes: &wgpu::Buffer,
        offset: u64,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("game pass"),
            layout: &self.screen_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(input),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(other),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.smooth),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: passes,
                        offset,
                        size: NonZeroU64::new(std::mem::size_of::<PassUniform>() as u64),
                    }),
                },
            ],
        })
    }

    /// Draw the frame `prepare` drew into egui's pass (whose viewport egui
    /// set to the scene's place).
    fn paint(&self, pass: &mut wgpu::RenderPass<'static>, frame: &GpuFrame) {
        let (Some(view), Some(blit)) =
            (self.views.get(&frame.owner), self.blits.get(&frame.target))
        else {
            return;
        };
        let Some(output) = &view.output else {
            return;
        };
        pass.set_pipeline(blit);
        pass.set_bind_group(0, output, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    //! Frames drawn on a real GPU and read back. Machines without one
    //! (most CI runners) skip them, saying so; the shaders are checked
    //! without a GPU in `shaders`.

    use super::*;

    const SIDE: u32 = 8;

    fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            ready(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))?.ok()?;
        let info = adapter.get_info();
        eprintln!("GPU renderer tests on {} ({:?})", info.name, info.backend);
        ready(adapter.request_device(&wgpu::DeviceDescriptor::default()))?.ok()
    }

    /// An 8 x 8 point frame at one pixel per point.
    fn frame() -> GpuFrame {
        GpuFrame {
            owner: 1,
            target: GpuTarget::new(wgpu::TextureFormat::Rgba8Unorm),
            size: [SIDE as f32; 2],
            time: 0.0,
            nearest: true,
            instances: Vec::new(),
            batches: Vec::new(),
            ambient: None,
            lights: Vec::new(),
            passes: Vec::new(),
            textures: Vec::new(),
            shaders: Vec::new(),
        }
    }

    const WHITE: Uuid = Uuid::from_u128(1);

    /// A sprite of a white pixel tinted `color` (premultiplied), covering
    /// the frame, drawn with `blend` and `shader`.
    fn sprite(frame: &mut GpuFrame, color: [f32; 4], blend: BlendMode, shader: Option<u32>) {
        if frame.textures.is_empty() {
            frame.textures.push(TextureUpload {
                id: WHITE,
                size: (1, 1),
                pixels: vec![255; 4],
            });
        }
        let first = frame.instances.len() as u32;
        frame.instances.push(SpriteInstance {
            center: [SIDE as f32 / 2.0; 2],
            size: [SIDE as f32; 2],
            rotation: [1.0, 0.0],
            uv_min: [0.0, 0.0],
            uv_max: [1.0, 1.0],
            color,
            params: [0.0; 4],
        });
        frame.batches.push(Batch {
            texture: WHITE,
            blend,
            shader,
            instances: first..first + 1,
        });
    }

    /// Draw `frame` as egui-wgpu would, into a black target: its pixels.
    fn draw(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &mut GpuRenderer,
        frame: &GpuFrame,
    ) -> Vec<[u8; 4]> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.prepare(device, queue, &mut encoder, frame, 1.0);
        let size = wgpu::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: frame.target.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        {
            let mut pass =
                begin_pass(&mut encoder, "egui", &view, wgpu::Color::BLACK).forget_lifetime();
            renderer.paint(&mut pass, frame);
        }
        let row = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = buffer(
            device,
            "readback",
            u64::from(row * SIDE),
            wgpu::BufferUsages::MAP_READ,
        );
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
                    rows_per_image: Some(SIDE),
                },
            },
            size,
        );
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |_| {});
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .unwrap();
        let bytes = readback.get_mapped_range(..).unwrap();
        (0..SIDE)
            .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
            .map(|(x, y)| {
                let at = (y * row + x * 4) as usize;
                [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]
            })
            .collect()
    }

    fn close(actual: [u8; 4], expected: [u8; 4]) -> bool {
        actual
            .iter()
            .zip(expected)
            .all(|(a, e)| (*a as i32 - e as i32).abs() <= 3)
    }

    #[test]
    fn test_game_shaders_are_read_checked_and_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let path: Arc<Path> = Arc::from(dir.path().join("tint.wgsl"));
        let good = "fn fragment(input: SpriteInput) -> vec4<f32> { return input.color; }";
        std::fs::write(&path, good).unwrap();
        let mut gpu = GpuState::new(GpuTarget::new(wgpu::TextureFormat::Rgba8Unorm));
        let mut uploads = Vec::new();
        let id = gpu.shader(&path, false, &mut uploads);
        assert!(id.is_some());
        assert_eq!(uploads.len(), 1);
        // Asked for again soon after: neither read nor sent again
        uploads.clear();
        assert_eq!(gpu.shader(&path, false, &mut uploads), id);
        assert!(uploads.is_empty());

        // Changed and broken: reported, and not used
        std::fs::write(&path, good.replace("input.color", "nothing")).unwrap();
        for file in gpu.shaders.values_mut() {
            file.checked = None;
        }
        assert_eq!(gpu.shader(&path, false, &mut uploads), None);
        assert!(uploads.is_empty());
        assert!(LOGGER.get_console_messages().iter().any(|message| {
            message.text.contains("Shader not used") && message.text.contains("tint.wgsl:1:")
        }));
        // A missing file, as a post shader
        let missing: Arc<Path> = Arc::from(dir.path().join("missing.wgsl"));
        assert_eq!(gpu.shader(&missing, true, &mut uploads), None);
    }

    #[test]
    fn test_frames_batch_sprites_drawn_alike_and_send_images_once() {
        use crate::scene::{AttributeValue, Scene};

        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("box.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 128]))
            .save(&image)
            .unwrap();
        let mut scene = Scene::new("batches").unwrap();
        for (index, blend) in ["alpha", "alpha", "add", "alpha"].iter().enumerate() {
            let id = scene.create_entity("box").unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            entity.add_image(image.clone()).unwrap();
            entity
                .set_position(index as f32 * 10.0, 0.0, index as f32)
                .unwrap();
            entity
                .set_or_create_attribute("blend", AttributeValue::String(blend.to_string()))
                .unwrap();
        }
        let mut engine = RenderEngine::new();
        engine.update_viewport_size(100.0, 100.0);
        let queue = engine.render(&scene);
        let effects = super::super::SceneEffects::default();
        let draw = SceneDraw {
            queue: &queue,
            origin: egui::pos2(5.0, 5.0),
            clip: egui::Rect::from_min_size(egui::pos2(5.0, 5.0), egui::vec2(100.0, 100.0)),
            effects: &effects,
            frame_scale: 1.0,
            time: 0.0,
        };
        let mut gpu = GpuState::new(GpuTarget::new(wgpu::TextureFormat::Rgba8Unorm));
        let frame = engine.gpu_frame(&mut gpu, &draw);
        let blends: Vec<(BlendMode, Range<u32>)> = frame
            .batches
            .iter()
            .map(|batch| (batch.blend, batch.instances.clone()))
            .collect();
        assert_eq!(
            blends,
            vec![
                (BlendMode::Alpha, 0..2),
                (BlendMode::Add, 2..3),
                (BlendMode::Alpha, 3..4),
            ]
        );
        // Placed from the target's corner; the image premultiplied
        assert_eq!(frame.instances[1].center, [11.0, 1.0]);
        assert_eq!(frame.textures.len(), 1);
        assert_eq!(&frame.textures[0].pixels[..4], &[128, 0, 0, 128]);
        let again = engine.gpu_frame(&mut gpu, &draw);
        assert!(again.textures.is_empty(), "sent once");
    }

    #[test]
    fn test_frames_draw_on_the_gpu() {
        let Some((device, queue)) = device() else {
            eprintln!("No GPU adapter: the GPU renderer's frames aren't drawn here");
            return;
        };
        let mut renderer = GpuRenderer::new(&device);
        let middle = (SIDE / 2 * SIDE + SIDE / 2) as usize;
        let red = [1.0, 0.0, 0.0, 1.0];

        // A red sprite, then green light added over it
        let mut plain = frame();
        sprite(&mut plain, red, BlendMode::Alpha, None);
        let pixels = draw(&device, &queue, &mut renderer, &plain);
        assert!(
            close(pixels[middle], [255, 0, 0, 255]),
            "{:?}",
            pixels[middle]
        );
        let mut added = frame();
        sprite(&mut added, red, BlendMode::Alpha, None);
        sprite(&mut added, [0.0, 0.5, 0.0, 0.0], BlendMode::Add, None);
        let pixels = draw(&device, &queue, &mut renderer, &added);
        assert!(
            close(pixels[middle], [255, 128, 0, 255]),
            "{:?}",
            pixels[middle]
        );
        // Multiplied by half gray
        let mut multiplied = frame();
        sprite(&mut multiplied, red, BlendMode::Alpha, None);
        sprite(
            &mut multiplied,
            [0.5, 0.5, 0.5, 1.0],
            BlendMode::Multiply,
            None,
        );
        let pixels = draw(&device, &queue, &mut renderer, &multiplied);
        assert!(
            close(pixels[middle], [128, 0, 0, 255]),
            "{:?}",
            pixels[middle]
        );

        // Lit by a dim ambient light, brighter in a light's middle
        let mut lit = frame();
        sprite(&mut lit, red, BlendMode::Alpha, None);
        lit.ambient = Some([0.25; 3]);
        let mut light = Light {
            center: (SIDE as f32 / 2.0, SIDE as f32 / 2.0),
            radius: 4.0,
            color: [1.0; 3],
            outline: None,
        };
        light_triangles(&mut lit.lights, &light, [0.0; 2]);
        let pixels = draw(&device, &queue, &mut renderer, &lit);
        assert!(pixels[0][0] < 80, "the corner, dim: {:?}", pixels[0]);
        assert!(
            pixels[middle][0] > 200,
            "the light's middle: {:?}",
            pixels[middle]
        );
        // Blocked: lit only within its outline, the left half here
        let (c, r) = (SIDE as f32 / 2.0, 4.0);
        light.outline = Some(vec![(c, c - r), (c - r, c - r), (c - r, c + r), (c, c + r)]);
        lit.lights.clear();
        light_triangles(&mut lit.lights, &light, [0.0; 2]);
        let pixels = draw(&device, &queue, &mut renderer, &lit);
        let (left, right) = (
            (SIDE / 2 * SIDE + 3) as usize,
            (SIDE / 2 * SIDE + 5) as usize,
        );
        assert!(
            pixels[left][0] > 200 && pixels[right][0] < 80,
            "{:?} {:?}",
            pixels[left],
            pixels[right]
        );

        // A vignette darkens the corners, not the middle
        let mut vignette = frame();
        sprite(&mut vignette, red, BlendMode::Alpha, None);
        vignette.passes.push(Pass::Vignette(1.0));
        let pixels = draw(&device, &queue, &mut renderer, &vignette);
        assert!(
            pixels[0][0] < 200 && pixels[middle][0] > 240,
            "{:?} {:?}",
            pixels[0],
            pixels[middle]
        );
        // Bloom, pixelate and color adjustments run (gray: equal channels)
        let mut chain = frame();
        sprite(&mut chain, red, BlendMode::Alpha, None);
        chain.passes = vec![
            Pass::Pixelate(2.0),
            Pass::Bloom {
                strength: 1.0,
                threshold: 0.5,
            },
            Pass::Adjust([0.0, 1.0, 0.0]),
        ];
        let [r, g, b, _] = draw(&device, &queue, &mut renderer, &chain)[middle];
        assert!(r == g && g == b && r > 0, "{:?}", (r, g, b));

        // The game's shaders: a sprite turned blue, and the frame inverted
        let blue = "fn fragment(input: SpriteInput) -> vec4<f32> { return vec4<f32>(0.0, 0.0, 1.0, 1.0); }";
        let invert = "fn post(input: PostInput) -> vec4<f32> { let c = screen_texture(input.uv); return vec4<f32>(c.a - c.rgb, c.a); }";
        let mut custom = frame();
        custom.shaders = vec![
            ShaderUpload {
                id: 1,
                post: false,
                source: shaders::custom_sprite_shader(blue, "blue.wgsl").unwrap(),
                label: "blue.wgsl".into(),
            },
            ShaderUpload {
                id: 2,
                post: true,
                source: shaders::custom_post_shader(invert, "invert.wgsl").unwrap(),
                label: "invert.wgsl".into(),
            },
        ];
        sprite(&mut custom, red, BlendMode::Alpha, Some(1));
        let pixels = draw(&device, &queue, &mut renderer, &custom);
        assert!(
            close(pixels[middle], [0, 0, 255, 255]),
            "{:?}",
            pixels[middle]
        );
        custom.shaders.clear();
        custom.passes.push(Pass::Shader {
            id: 2,
            params: [0.0; 4],
        });
        let pixels = draw(&device, &queue, &mut renderer, &custom);
        assert!(
            close(pixels[middle], [255, 255, 0, 255]),
            "{:?}",
            pixels[middle]
        );
    }
}

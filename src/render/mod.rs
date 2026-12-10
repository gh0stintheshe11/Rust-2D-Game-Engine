//! Sprite rendering: camera, texture caches, the render queue, and the
//! painters.
//!
//! Rendering is split in two: [`RenderEngine::render`] turns a scene into a
//! z-sorted queue of draw commands in viewport-relative screen space, and
//! [`RenderEngine::paint_scene`] paints them: with the GPU renderer (wgpu,
//! see [`GpuTarget`]) when the window gave one, which draws blend modes, the
//! game's shaders, lights and post-processing; otherwise with egui
//! ([`paint_sprites`]), which draws sprites and what blending it can.

use crate::fast_hash::{FastMap, FastSet};
use crate::logger::LOGGER;
use crate::physics::{ColliderOutline, ColliderShape, ROUNDED_CORNER_FRACTION};
use crate::scene::{Entity, ParentCache, Scene, Tilemap, WorldTransform};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

mod animation;
pub mod atlas;
mod camera;
mod effects;
mod fonts;
mod gpu;
mod hud;
pub mod offscreen;
mod parallax;
mod particles;
pub mod shaders;
mod shadows;
mod text;
mod transition;
pub mod ui_elements;

pub use animation::{DEFAULT_ANIMATION_FPS, advance_animations, parse_frames};
pub use atlas::{ATLAS_ATTRIBUTE, Atlas, AtlasFrame, AtlasTag, FRAME_NAME_ATTRIBUTE, TagDirection};
pub use camera::{Camera, CameraFollow, CameraRig, MAX_CAMERA_SHAKES};
pub use effects::{
    AMBIENT_LIGHT, BLEND_ATTRIBUTE, BLEND_MODES, BlendMode, DEFAULT_BLOOM_THRESHOLD, LIGHT_COLOR,
    LIGHT_INTENSITY, LIGHT_RADIUS, Light, Lighting, POST_BLOOM, POST_BLOOM_THRESHOLD,
    POST_BRIGHTNESS, POST_CONTRAST, POST_PARAMS, POST_PIXELATE, POST_SATURATION, POST_SHADER,
    POST_VIGNETTE, PostEffect, SHADER_ATTRIBUTE, SHADER_PARAMS, SpriteShader,
};
pub use fonts::GameFonts;
pub use gpu::GpuTarget;
pub use hud::{
    HudButton, HudCircle, HudClip, HudImage, HudItem, HudLabel, HudLine, HudRect, HudTextField,
    TEXT_FIELD_PADDING, paint_hud,
};
pub use parallax::{MAX_REPEATS, PARALLAX, REPEAT_X, REPEAT_Y, parallax_of};
pub use particles::{
    EMITTER_MARKER_SIZE, MAX_BURST, MAX_PARTICLES, PARTICLE_TEXTURE_ID, ParticleBurst,
    ParticleSettings, ParticleSystem, is_particle_emitter,
};
pub use shadows::CASTS_SHADOW;
pub use text::{HudText, TextAlign, paint_texts, parse_color, parse_rgba};
pub use transition::{TRANSITIONS, Transition, TransitionKind};
pub use ui_elements::{
    UI_ATTRIBUTE, UI_KINDS, UI_SIZE, UiElement, UiKind, is_ui_element, ui_elements,
};

/// One sprite draw command in viewport-relative screen space.
#[derive(Debug, Clone)]
pub struct RenderQueueEntry {
    pub entity_id: Uuid,
    pub texture_id: Uuid,
    pub screen_pos: (f32, f32),
    pub screen_size: (f32, f32),
    /// Part of the texture to show, in texture coordinates (0..1). A min
    /// above the max mirrors the sprite along that axis.
    pub uv: egui::Rect,
    /// Color the texture is multiplied by (premultiplied alpha); white
    /// shows the image as is.
    pub tint: egui::Color32,
    /// Rotation around the sprite center, in radians (entity attribute is in degrees).
    pub rotation: f32,
    pub z: f32,
    /// What the entry draws instead of a sprite: a tilemap's visible tiles,
    /// a particle emitter's particles, or the copies of a repeated sprite
    /// (see [`REPEAT_X`]); `None` for a sprite. The entry's `screen_pos` and
    /// `screen_size` then cover the whole map, the emitter's marker (see
    /// [`EMITTER_MARKER_SIZE`]), or the sprite's own copy.
    pub quads: Option<Vec<Quad>>,
    /// How it blends with what's under it (its `blend` attribute).
    pub blend: BlendMode,
    /// A shader of the game's it's drawn with (its `shader` attribute), on
    /// the GPU renderer. (Boxed: most entries have none, and the queue is
    /// sorted, its entries moved, every frame.)
    pub shader: Option<Box<SpriteShader>>,
}

/// A scene's lighting and post-processing (see
/// [`RenderEngine::scene_effects`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneEffects {
    pub lighting: Option<Lighting>,
    pub post: Vec<PostEffect>,
}

/// What [`RenderEngine::paint_scene`] paints, and where.
pub struct SceneDraw<'a> {
    /// The render queue; its positions are from `origin`.
    pub queue: &'a [RenderQueueEntry],
    /// The screen position of the viewport's top-left corner.
    pub origin: egui::Pos2,
    /// Where the scene shows on screen: it's painted into this, and cut
    /// to it.
    pub clip: egui::Rect,
    pub effects: &'a SceneEffects,
    /// Screen points per camera frame pixel: the size of `post_pixelate`'s
    /// pixels.
    pub frame_scale: f32,
    /// Seconds the game has played: shaders' `time`.
    pub time: f32,
}

/// A color as the egui painter can blend it: additive light has no
/// opacity (premultiplied), so it only adds; the other modes blend as
/// alpha.
fn egui_blend(color: egui::Color32, blend: BlendMode) -> egui::Color32 {
    match blend {
        BlendMode::Add => {
            egui::Color32::from_rgba_premultiplied(color.r(), color.g(), color.b(), 0)
        }
        _ => color,
    }
}

/// How opaque hidden and inactive entities are drawn while editing (see
/// [`RenderEngine::set_show_hidden`]).
pub const HIDDEN_OPACITY: f32 = 0.35;

/// Fade what an entry draws by `factor` (premultiplied colors).
fn fade(entry: &mut RenderQueueEntry, factor: f32) {
    entry.tint = entry.tint.gamma_multiply(factor);
    for quad in entry.quads.iter_mut().flatten() {
        quad.color = quad.color.gamma_multiply(factor);
    }
}

/// A textured rectangle on screen: a tile of a tilemap, or a particle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    /// Viewport-relative screen rect.
    pub rect: egui::Rect,
    /// Part of the texture (0..1).
    pub uv: egui::Rect,
    /// Color the texture is multiplied by (premultiplied alpha).
    pub color: egui::Color32,
}

/// What drawing a tilemap's cells takes, worked out once per map.
struct TileLayout {
    /// The entity's `x`/`y`: cell (0, 0)'s top-left corner
    origin: (f32, f32),
    tile: (f32, f32),
    zoom: f32,
    camera: Camera,
    image_size: (u32, u32),
    /// How far each tile's texture rectangle is inset
    inset: egui::Vec2,
    tint: egui::Color32,
}

/// The quads of a tilemap's tiles in `cells` (columns and rows, inclusive);
/// `shown` gives the tile a cell's tile shows, its animation frame. Generic,
/// so maps without animations pay nothing for them.
fn tile_quads(
    tilemap: &Tilemap,
    cells: ((i32, i32), (i32, i32)),
    layout: &TileLayout,
    shown: impl Fn(u32) -> u32,
) -> Vec<Quad> {
    let (tile, zoom) = (layout.tile, layout.zoom);
    // At most the cells in range: allocated once instead of growing
    let span = |(first, last): (i32, i32)| (last as i64 - first as i64 + 1).clamp(0, 1 << 20);
    let capacity = (span(cells.0) * span(cells.1)).min(tilemap.tile_count_bound()) as usize;
    let mut quads = Vec::with_capacity(capacity);
    quads.extend(
        tilemap
            .tiles_in(cells.0, cells.1)
            .map(|((column, row), number)| {
                let world = (
                    layout.origin.0 + column as f32 * tile.0,
                    layout.origin.1 + row as f32 * tile.1,
                );
                let screen = layout.camera.world_to_screen(world);
                let (uv, _) = sheet_frame(layout.image_size, tile, shown(number) as i64);
                Quad {
                    rect: egui::Rect::from_min_size(
                        egui::pos2(screen.0, screen.1),
                        egui::vec2(tile.0 * zoom, tile.1 * zoom),
                    ),
                    uv: uv.shrink2(layout.inset),
                    color: layout.tint,
                }
            }),
    );
    quads
}

/// The whole texture, unmirrored.
const FULL_UV: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));

/// An entity's `frame_size` attribute (Vector2), when it describes frames of
/// at least one pixel: the entity's image is then a sprite sheet.
pub fn frame_size(entity: &Entity) -> Option<(f32, f32)> {
    entity
        .get_vector2("frame_size")
        .filter(|(w, h)| w.is_finite() && h.is_finite() && *w >= 1.0 && *h >= 1.0)
}

/// Frame number `frame` of a sprite sheet: the image cut into a grid of
/// `frame_size` cells (at most the image's size), numbered left to right,
/// then top to bottom; numbers wrap around. Returns the frame's texture
/// rectangle and its size in pixels.
pub fn sheet_frame(
    image_size: (u32, u32),
    frame_size: (f32, f32),
    frame: i64,
) -> (egui::Rect, (f32, f32)) {
    let (image_w, image_h) = (image_size.0.max(1) as f32, image_size.1.max(1) as f32);
    let (frame_w, frame_h) = (frame_size.0.min(image_w), frame_size.1.min(image_h));
    let columns = ((image_w / frame_w).floor() as i64).max(1);
    let rows = ((image_h / frame_h).floor() as i64).max(1);
    let index = frame.rem_euclid(columns * rows);
    let (column, row) = (index % columns, index / columns);
    let uv = egui::Rect::from_min_size(
        egui::pos2(
            column as f32 * frame_w / image_w,
            row as f32 * frame_h / image_h,
        ),
        egui::vec2(frame_w / image_w, frame_h / image_h),
    );
    (uv, (frame_w, frame_h))
}

/// The part of an entity's image its sprite shows (texture rectangle and
/// size in pixels): the frame selected by its `frame` attribute when it has
/// a `frame_size`, otherwise the whole image.
fn sprite_frame(entity: &Entity, image_size: (u32, u32)) -> (egui::Rect, (f32, f32)) {
    match frame_size(entity) {
        Some(frame_size) => {
            let frame = entity
                .get_float("frame")
                .filter(|frame| frame.is_finite())
                .unwrap_or(0.0)
                .floor() as i64;
            sheet_frame(image_size, frame_size, frame)
        }
        None => (FULL_UV, (image_size.0 as f32, image_size.1 as f32)),
    }
}

/// Paint part of a texture (`uv`, see [`RenderQueueEntry::uv`]) into `rect`,
/// multiplied by `tint` and rotated by `rotation` radians around the rect's
/// center.
pub fn paint_sprite(
    painter: &egui::Painter,
    texture_id: egui::TextureId,
    rect: egui::Rect,
    uv: egui::Rect,
    tint: egui::Color32,
    rotation: f32,
) {
    let mut mesh = egui::Mesh::with_texture(texture_id);
    add_quad(&mut mesh, rect, uv, tint, rotation);
    painter.add(mesh);
}

/// Paint render queue entries in order, with as few meshes as possible:
/// consecutive entries with the same texture share one mesh, which egui
/// draws in one go. `origin` is the screen position of the viewport the
/// entries' positions are relative to; `texture` gives the GPU texture of a
/// [`RenderQueueEntry::texture_id`] (entries without one are skipped).
pub fn paint_sprites(
    painter: &egui::Painter,
    origin: egui::Pos2,
    entries: &[RenderQueueEntry],
    mut texture: impl FnMut(Uuid) -> Option<egui::TextureId>,
) {
    let mut mesh: Option<egui::Mesh> = None;
    for entry in entries {
        // An emitter without particles, say
        if entry.quads.as_ref().is_some_and(Vec::is_empty) {
            continue;
        }
        let Some(texture_id) = texture(entry.texture_id) else {
            continue;
        };
        if let Some(current) = mesh.take_if(|current| current.texture_id != texture_id) {
            painter.add(current);
        }
        let mesh = mesh.get_or_insert_with(|| egui::Mesh::with_texture(texture_id));
        // A tilemap's or emitter's quads at once, instead of growing quad by
        // quad (meshes of a big map are hundreds of kilobytes)
        if let Some(quads) = &entry.quads {
            mesh.reserve_vertices(quads.len() * 4);
            mesh.reserve_triangles(quads.len() * 2);
        }
        match &entry.quads {
            None => add_quad(
                mesh,
                entry.screen_rect(origin),
                entry.uv,
                egui_blend(entry.tint, entry.blend),
                entry.rotation,
            ),
            Some(quads) => {
                for quad in quads {
                    let rect = quad.rect.translate(origin.to_vec2());
                    add_quad(
                        mesh,
                        rect,
                        quad.uv,
                        egui_blend(quad.color, entry.blend),
                        0.0,
                    );
                }
            }
        }
    }
    if let Some(mesh) = mesh {
        painter.add(mesh);
    }
}

impl RenderQueueEntry {
    /// The sprite's rect on screen, before rotation, given the screen
    /// position of the viewport's top-left corner.
    pub fn screen_rect(&self, origin: egui::Pos2) -> egui::Rect {
        egui::Rect::from_min_size(
            origin + egui::vec2(self.screen_pos.0, self.screen_pos.1),
            egui::vec2(self.screen_size.0, self.screen_size.1),
        )
    }
}

/// Append a textured quad: `uv` of the texture in `rect`, multiplied by
/// `tint`, rotated by `rotation` radians around the rect's center.
fn add_quad(
    mesh: &mut egui::Mesh,
    rect: egui::Rect,
    uv: egui::Rect,
    tint: egui::Color32,
    rotation: f32,
) {
    let center = rect.center();
    let (sin, cos) = rotation.sin_cos();
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    // Corner by corner, so a mirrored uv rect mirrors the image
    let uvs = [
        egui::pos2(uv.min.x, uv.min.y),
        egui::pos2(uv.max.x, uv.min.y),
        egui::pos2(uv.max.x, uv.max.y),
        egui::pos2(uv.min.x, uv.max.y),
    ];

    let first = mesh.vertices.len() as u32;
    for (corner, uv) in corners.iter().zip(uvs) {
        let rel = *corner - center;
        let rotated = egui::vec2(rel.x * cos - rel.y * sin, rel.x * sin + rel.y * cos);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: center + rotated,
            uv,
            color: tint,
        });
    }
    mesh.indices
        .extend([0, 1, 2, 0, 2, 3].map(|index| first + index));
}

/// Outline color of sensors (trigger zones), whatever their shape.
pub const SENSOR_OUTLINE_COLOR: egui::Color32 = egui::Color32::GREEN;

/// Color of one-way platforms' outlines: their top edge.
pub const ONE_WAY_OUTLINE_COLOR: egui::Color32 = egui::Color32::from_rgb(0, 200, 255);

/// Color of joints' outlines: their ends and what's between them.
pub const JOINT_OUTLINE_COLOR: egui::Color32 = egui::Color32::from_rgb(235, 90, 235);

/// Paint a joint, its ends given on screen (the end on its entity first): a
/// rope or a spring as a line between its ends (dashed for a spring), a
/// hinge or a slider as a ring around its point, a weld as a square.
pub fn paint_joint_outline(
    painter: &egui::Painter,
    kind: crate::physics::JointKind,
    ends: [egui::Pos2; 2],
) {
    use crate::physics::JointKind;
    let stroke = egui::Stroke::new(1.5, JOINT_OUTLINE_COLOR);
    match kind {
        JointKind::Rope => {
            painter.line_segment(ends, stroke);
        }
        JointKind::Spring => {
            painter.extend(egui::Shape::dashed_line(&ends, stroke, 6.0, 3.0));
        }
        JointKind::Hinge | JointKind::Slider => {
            painter.circle_stroke(ends[0], 5.0, stroke);
        }
        JointKind::Weld => {
            painter.rect_stroke(
                egui::Rect::from_center_size(ends[0], egui::vec2(8.0, 8.0)),
                0.0,
                stroke,
                egui::StrokeKind::Middle,
            );
        }
    }
    for end in ends {
        painter.circle_filled(end, 2.0, JOINT_OUTLINE_COLOR);
    }
}

/// Paint a collider outline given in viewport-relative screen space (see
/// [`RenderEngine::render_colliders`]); `origin` is the viewport's top-left.
/// Solid circles are red and solid rectangles (rounded or not) and slopes
/// blue; sensors are
/// [`SENSOR_OUTLINE_COLOR`]; one-way platforms, solid only from above, are
/// their top edge in [`ONE_WAY_OUTLINE_COLOR`].
pub fn paint_collider_outline(
    painter: &egui::Painter,
    outline: &ColliderOutline,
    origin: egui::Pos2,
) {
    let center = origin + egui::vec2(outline.center.0, outline.center.1);
    let color = |solid: egui::Color32| {
        if outline.is_sensor {
            SENSOR_OUTLINE_COLOR
        } else {
            solid
        }
    };
    match outline.shape {
        ColliderShape::Circle => {
            painter.circle_stroke(
                center,
                outline.size.0 / 2.0,
                egui::Stroke::new(1.0, color(egui::Color32::RED)),
            );
        }
        ColliderShape::Rectangle => {
            let (half_w, half_h) = (outline.size.0 / 2.0, outline.size.1 / 2.0);
            let (sin, cos) = outline.rotation.sin_cos();
            let corners = [
                (-half_w, -half_h),
                (half_w, -half_h),
                (half_w, half_h),
                (-half_w, half_h),
            ]
            .map(|(x, y)| center + egui::vec2(x * cos - y * sin, x * sin + y * cos));
            if outline.one_way && !outline.is_sensor {
                painter.line_segment(
                    [corners[0], corners[1]],
                    egui::Stroke::new(2.0, ONE_WAY_OUTLINE_COLOR),
                );
            } else {
                painter.add(egui::Shape::closed_line(
                    corners.to_vec(),
                    egui::Stroke::new(1.0, color(egui::Color32::BLUE)),
                ));
            }
        }
        ColliderShape::RoundedRectangle => {
            // Each corner a quarter circle, in a few segments
            let (half_w, half_h) = (outline.size.0 / 2.0, outline.size.1 / 2.0);
            let radius = outline.size.0.min(outline.size.1) * ROUNDED_CORNER_FRACTION;
            let (sin, cos) = outline.rotation.sin_cos();
            let corners = [
                (half_w - radius, half_h - radius, 0.0),
                (radius - half_w, half_h - radius, 0.5),
                (radius - half_w, radius - half_h, 1.0),
                (half_w - radius, radius - half_h, 1.5),
            ];
            let points = corners
                .iter()
                .flat_map(|&(x, y, start)| {
                    (0..=4).map(move |step| {
                        let angle = (start + step as f32 / 8.0) * std::f32::consts::PI;
                        (x + radius * angle.cos(), y + radius * angle.sin())
                    })
                })
                .map(|(x, y)| center + egui::vec2(x * cos - y * sin, x * sin + y * cos))
                .collect();
            painter.add(egui::Shape::closed_line(
                points,
                egui::Stroke::new(1.0, color(egui::Color32::BLUE)),
            ));
        }
        ColliderShape::Slope(kind) => {
            // The slope's polygon, in its cell (the outline's rectangle)
            let (sin, cos) = outline.rotation.sin_cos();
            let corners = kind
                .shape()
                .iter()
                .map(|&(x, y)| {
                    let (x, y) = ((x - 0.5) * outline.size.0, (y - 0.5) * outline.size.1);
                    center + egui::vec2(x * cos - y * sin, x * sin + y * cos)
                })
                .collect();
            painter.add(egui::Shape::closed_line(
                corners,
                egui::Stroke::new(1.0, color(egui::Color32::BLUE)),
            ));
        }
    }
}

/// Decoded RGBA pixels of one image file.
#[derive(Debug, Clone)]
pub struct TextureInfo {
    pub data: Vec<u8>,
    /// Width and height in pixels.
    pub dimensions: (u32, u32),
}

/// How a scene's default camera maps onto a viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GameView {
    /// Render camera showing the camera entity's frame, scaled to fit.
    pub camera: Camera,
    /// Viewport-relative rect `(x, y, width, height)` covered by the camera
    /// frame; the rest of the viewport is letterboxing.
    pub frame: (f32, f32, f32, f32),
}

/// The frame a scene's default camera shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFrame {
    /// World-space top-left corner. The camera entity's `x`/`y` is the
    /// frame's center.
    pub world_min: (f32, f32),
    /// World-space size: the camera's `width` × `height` divided by its
    /// `zoom`.
    pub world_size: (f32, f32),
    /// The camera's `width` × `height`: the frame's size in its own pixels,
    /// which is the coordinate space of [`HudText`].
    pub size: (f32, f32),
}

impl CameraFrame {
    /// A world position in the frame's own pixels: (0, 0) is the frame's
    /// top-left corner, and the frame is [`size`](Self::size) pixels big.
    pub fn world_to_pixels(&self, world: (f32, f32)) -> (f32, f32) {
        (
            (world.0 - self.world_min.0) * self.size.0 / self.world_size.0,
            (world.1 - self.world_min.1) * self.size.1 / self.world_size.1,
        )
    }
}

/// The scene's default camera frame, or `None` when the scene has no usable
/// camera (missing, or a size or zoom that isn't positive).
pub fn camera_frame(scene: &Scene) -> Option<CameraFrame> {
    let camera = scene.get_entity(scene.default_camera?).ok()?;
    // A camera under a parent (the player) goes where it takes it
    let center = scene.world_transform_of(camera);
    let zoom = camera.get_camera_zoom();
    let size = (camera.get_camera_width(), camera.get_camera_height());
    let world_size = (size.0 / zoom, size.1 / zoom);
    let positive = |v: f32| v.is_finite() && v > 0.0;
    if ![size.0, size.1, world_size.0, world_size.1]
        .into_iter()
        .all(positive)
    {
        return None;
    }
    Some(CameraFrame {
        world_min: (center.x - world_size.0 / 2.0, center.y - world_size.1 / 2.0),
        world_size,
        size,
    })
}

/// Fit the scene's default camera frame (see [`camera_frame`]) into a
/// viewport of `viewport_size`, scaled uniformly and letterboxed when the
/// aspect ratios differ. Returns `None` when the scene has no usable camera.
pub fn game_view(scene: &Scene, viewport_size: (f32, f32)) -> Option<GameView> {
    let frame = camera_frame(scene)?;
    let (viewport_w, viewport_h) = viewport_size;
    if !(viewport_w > 0.0 && viewport_h > 0.0) {
        return None;
    }
    let (frame_w, frame_h) = frame.world_size;

    let scale = (viewport_w / frame_w).min(viewport_h / frame_h);
    let shown = (frame_w * scale, frame_h * scale);
    let offset = ((viewport_w - shown.0) / 2.0, (viewport_h - shown.1) / 2.0);

    Some(GameView {
        camera: Camera {
            position: (
                frame.world_min.0 - offset.0 / scale,
                frame.world_min.1 - offset.1 / scale,
            ),
            zoom: scale,
        },
        frame: (offset.0, offset.1, shown.0, shown.1),
    })
}

/// Turns scenes into draw commands and keeps decoded images and GPU textures
/// cached by file path.
#[derive(Clone)]
pub struct RenderEngine {
    viewport_size: (f32, f32),
    // (The texture maps are asked for every sprite, every frame: hashed
    // quickly)
    texture_cache: FastMap<Uuid, TextureInfo>,
    // GPU-side textures, uploaded once per texture and reused every frame.
    // TextureHandle is an Arc internally, so cloning the engine shares them.
    egui_textures: FastMap<Uuid, egui::TextureHandle>,
    // Images that failed to load; not retried until the cache is cleared
    failed_textures: FastSet<Uuid>,
    // Invalid values (`tint`, `blend`, ...) already reported
    reported: HashSet<String>,
    // The GPU renderer's state, when there's one to draw with
    gpu: Option<gpu::GpuState>,
    // Shader files by the paths entities give
    shader_paths: FastMap<String, Arc<Path>>,
    // Texture ids of image paths: hashing a path into its id every frame,
    // for every sprite, would cost more than drawing it
    texture_ids: FastMap<PathBuf, Uuid>,
    // Cell size of the editor grid, in world units
    grid_size: f32,
    // Draw hidden and inactive entities, faded (the editor's scene view)
    show_hidden: bool,
    // How textures are sampled: smoothed, or nearest for pixel art
    texture_options: egui::TextureOptions,
    // Particles alive, by emitter (see `update_particles`)
    particles: ParticleSystem,
    // Seconds into tile animations (see `advance_tile_animations`)
    tile_clock: f32,
    // Where the scene placed its camera frame (see `set_parallax_origin`)
    parallax_origin: Option<(f32, f32)>,
    pub camera: Camera,
}

/// Cell size of [`RenderEngine::get_grid_lines`] unless set otherwise.
pub const DEFAULT_GRID_SIZE: f32 = 32.0;

impl Default for RenderEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderEngine {
    pub fn new() -> Self {
        Self {
            viewport_size: (0.0, 0.0),
            texture_cache: FastMap::default(),
            egui_textures: FastMap::default(),
            failed_textures: FastSet::default(),
            reported: HashSet::new(),
            gpu: None,
            shader_paths: FastMap::default(),
            texture_ids: FastMap::default(),
            grid_size: DEFAULT_GRID_SIZE,
            show_hidden: false,
            texture_options: egui::TextureOptions::LINEAR,
            particles: ParticleSystem::default(),
            tile_clock: 0.0,
            parallax_origin: None,
            camera: Camera::new(),
        }
    }

    /// Draw hidden and inactive entities too, faded to
    /// [`HIDDEN_OPACITY`], so they can be seen and picked while editing.
    /// Off by default: games never show them.
    pub fn set_show_hidden(&mut self, show: bool) {
        self.show_hidden = show;
    }

    /// Draw images with nearest filtering, crisp pixels at any scale, for
    /// pixel art; otherwise (the default) they're smoothed. Images already
    /// on the GPU are uploaded again.
    pub fn set_pixel_art(&mut self, pixel_art: bool) {
        let options = if pixel_art {
            egui::TextureOptions::NEAREST
        } else {
            egui::TextureOptions::LINEAR
        };
        if options != self.texture_options {
            self.texture_options = options;
            self.egui_textures.clear();
        }
    }

    /// Whether images are drawn for pixel art (see
    /// [`set_pixel_art`](Self::set_pixel_art)).
    pub fn pixel_art(&self) -> bool {
        self.texture_options == egui::TextureOptions::NEAREST
    }

    /// Set the cell size of [`get_grid_lines`](Self::get_grid_lines), in
    /// world units; sizes below 1 (or not finite) are ignored.
    pub fn set_grid_size(&mut self, size: f32) {
        if size.is_finite() && size >= 1.0 {
            self.grid_size = size;
        }
    }

    pub fn grid_size(&self) -> f32 {
        self.grid_size
    }

    /// Deterministic cache key for an image path.
    pub fn path_to_uuid(path: &Path) -> Uuid {
        Uuid::new_v5(&Uuid::NAMESPACE_URL, path.to_string_lossy().as_bytes())
    }

    /// The GPU texture of an image file and its size in pixels, loading it
    /// the first time; `None` if it can't be loaded (reported once).
    pub fn image_texture(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
    ) -> Option<(egui::TextureId, (u32, u32))> {
        let texture_id = self.load_texture(path)?;
        let dimensions = self.texture_cache.get(&texture_id)?.dimensions;
        Some((self.egui_texture_id(ctx, texture_id)?, dimensions))
    }

    /// [`path_to_uuid`](Self::path_to_uuid), cached.
    fn texture_id(&mut self, path: &Path) -> Uuid {
        if let Some(id) = self.texture_ids.get(path) {
            return *id;
        }
        let id = Self::path_to_uuid(path);
        self.texture_ids.insert(path.to_path_buf(), id);
        id
    }

    /// Decode (once) the image at `path` and return its cache key, or `None`
    /// if it can't be loaded. Failures are logged once per path.
    fn load_texture(&mut self, path: &Path) -> Option<Uuid> {
        let texture_id = self.texture_id(path);
        if self.texture_cache.contains_key(&texture_id) {
            return Some(texture_id);
        }
        if self.failed_textures.contains(&texture_id) {
            return None;
        }
        match image::open(path) {
            Ok(image) => {
                let rgba = image.to_rgba8();
                self.texture_cache.insert(
                    texture_id,
                    TextureInfo {
                        dimensions: rgba.dimensions(),
                        data: rgba.into_raw(),
                    },
                );
                Some(texture_id)
            }
            Err(e) => {
                LOGGER.warning(format!("Can't load image {}: {}", path.display(), e));
                self.failed_textures.insert(texture_id);
                None
            }
        }
    }

    /// Decoded pixels of an image that has been rendered at least once.
    pub fn get_texture(&self, path: &Path) -> Option<(&Vec<u8>, (u32, u32))> {
        self.texture_cache
            .get(&Self::path_to_uuid(path))
            .map(|info| (&info.data, info.dimensions))
    }

    /// Build the z-sorted (ascending) draw queue for the scene's entities
    /// that have an image and are inside the viewport, each where it is in
    /// the world (a child where its parents take it; a parallax layer where
    /// the camera's moves take it, see [`PARALLAX`]). Hidden and inactive
    /// entities are left out, or with [`set_show_hidden`](Self::set_show_hidden)
    /// drawn faded.
    pub fn render(&mut self, scene: &Scene) -> Vec<RenderQueueEntry> {
        let mut render_queue = Vec::new();
        // Each parent is worked out once, however many children it has
        let mut parents = ParentCache::default();
        let scroll = self.parallax_scroll(scene);
        let camera = self.camera;

        for (entity_id, entity) in &scene.entities {
            let shown = scene.is_visible_cached(entity, &mut parents);
            if !shown && !self.show_hidden {
                continue;
            }
            // A parallax layer is drawn as a camera that moved less (or
            // more) sees it
            if let Some(scroll) = scroll {
                let shift = parallax::parallax_shift(scene, entity, scroll);
                self.camera.position = (camera.position.0 - shift.0, camera.position.1 - shift.1);
            }
            let entry = self.entity_entry(*entity_id, entity, scene, &mut parents);
            self.camera = camera;
            let Some(mut entry) = entry else {
                continue;
            };
            if !shown {
                fade(&mut entry, HIDDEN_OPACITY);
            }
            render_queue.push(entry);
        }

        render_queue.extend(self.orphan_particle_entries(scene));

        // Lower z values are drawn first; total_cmp keeps the order total
        // (and the sort panic-free) even if a z is NaN
        render_queue.sort_by(|a, b| a.z.total_cmp(&b.z));
        render_queue
    }

    /// What draws an entity of `scene`, where it is in the world: its
    /// sprite, tilemap or particles, if any are on screen.
    fn entity_entry(
        &mut self,
        entity_id: Uuid,
        entity: &Entity,
        scene: &Scene,
        parents: &mut ParentCache,
    ) -> Option<RenderQueueEntry> {
        if let Some(tilemap) = &entity.tilemap {
            let world = scene.world_transform_cached(entity, parents);
            return self.tilemap_entry(entity_id, entity, tilemap, world);
        }
        // A UI element is drawn in the camera frame, not the world (see
        // ui_elements)
        if ui_elements::is_ui_element(entity) {
            return None;
        }
        // An emitter's image is its particles' texture
        if is_particle_emitter(entity) {
            let world = scene.world_transform_cached(entity, parents);
            return Some(self.emitter_entry(entity_id, entity, world));
        }
        let image_path = entity.get_image(0).ok()?;
        let texture_id = self.load_texture(image_path)?;
        let texture_info = self.texture_cache.get(&texture_id)?;
        // Worked out only for what draws something
        let world = scene.world_transform_cached(entity, parents);

        let rotation = world.rotation.to_radians();
        let scale = entity.get_vector2("scale").unwrap_or((1.0, 1.0));
        let image_size = texture_info.dimensions;
        let (flip_x, flip_y) = (
            entity.get_bool("flip_x") == Some(true),
            entity.get_bool("flip_y") == Some(true),
        );

        // An atlas frame is drawn where it goes in its whole size (its
        // transparent edges trimmed away), mirrored with the sprite
        let atlas = match atlas::entity_atlas(entity) {
            Some(Ok(atlas)) => Some(atlas),
            Some(Err(problem)) => {
                let message = format!("'{}': {}", entity.name, problem);
                if self.reported.insert(message.clone()) {
                    LOGGER.warning(message);
                }
                None
            }
            None => None,
        };
        let (mut uv, pixel_size, offset) = match &atlas {
            Some(atlas) => {
                let frame = atlas.entity_frame(entity);
                let [x, y, w, h] = frame.rect.map(|value| value as f32);
                let (image_w, image_h) = (image_size.0.max(1) as f32, image_size.1.max(1) as f32);
                let uv = egui::Rect::from_min_size(
                    egui::pos2(x / image_w, y / image_h),
                    egui::vec2(w / image_w, h / image_h),
                );
                let [source_w, source_h] = frame.source_size.map(|value| value as f32);
                let [left, top] = frame.offset.map(|value| value as f32);
                let left = if flip_x { source_w - left - w } else { left };
                let top = if flip_y { source_h - top - h } else { top };
                (uv, (w, h), Some(((left, top), (source_w, source_h))))
            }
            None => {
                let (uv, size) = sprite_frame(entity, image_size);
                (uv, size, None)
            }
        };
        if flip_x {
            std::mem::swap(&mut uv.min.x, &mut uv.max.x);
        }
        if flip_y {
            std::mem::swap(&mut uv.min.y, &mut uv.max.y);
        }

        let mut origin = (world.x, world.y);
        if let Some(((left, top), (source_w, source_h))) = offset {
            // The trimmed frame's middle, turned with the sprite around
            // the whole frame's middle
            let (half_w, half_h) = (source_w * scale.0 / 2.0, source_h * scale.1 / 2.0);
            let (dx, dy) = (
                (left + pixel_size.0 / 2.0) * scale.0 - half_w,
                (top + pixel_size.1 / 2.0) * scale.1 - half_h,
            );
            let (sin, cos) = rotation.sin_cos();
            let middle = (
                world.x + half_w + dx * cos - dy * sin,
                world.y + half_h + dx * sin + dy * cos,
            );
            origin = (
                middle.0 - pixel_size.0 * scale.0 / 2.0,
                middle.1 - pixel_size.1 * scale.1 / 2.0,
            );
        }
        let screen_pos = self.camera.world_to_screen(origin);
        let width = pixel_size.0 * self.camera.zoom * scale.0;
        let height = pixel_size.1 * self.camera.zoom * scale.1;

        // Repeated side by side across the view, unturned
        let repeat = parallax::repeats(entity);
        if repeat.0 || repeat.1 {
            let tint = self.sprite_tint(entity);
            let rect = egui::Rect::from_min_size(
                egui::pos2(screen_pos.0, screen_pos.1),
                egui::vec2(width, height),
            );
            let quads = parallax::repeated_quads(rect, uv, tint, repeat, self.viewport_size);
            if quads.is_empty() {
                return None;
            }
            return Some(RenderQueueEntry {
                entity_id,
                texture_id,
                screen_pos,
                screen_size: (width, height),
                uv,
                tint,
                rotation: 0.0,
                z: world.z,
                quads: Some(quads),
                blend: self.blend_mode(entity),
                shader: self.sprite_shader(entity),
            });
        }

        // Viewport culling
        let on_screen = screen_pos.0 <= self.viewport_size.0
            && screen_pos.0 + width >= 0.0
            && screen_pos.1 <= self.viewport_size.1
            && screen_pos.1 + height >= 0.0;
        if !on_screen {
            return None;
        }
        Some(RenderQueueEntry {
            entity_id,
            texture_id,
            screen_pos,
            screen_size: (width, height),
            uv,
            tint: self.sprite_tint(entity),
            rotation,
            z: world.z,
            quads: None,
            blend: self.blend_mode(entity),
            shader: self.sprite_shader(entity),
        })
    }

    /// The render queue entry of a tilemap at `world` (unturned): its tiles
    /// inside the viewport, or `None` when none are (or the tileset can't be
    /// loaded).
    fn tilemap_entry(
        &mut self,
        entity_id: Uuid,
        entity: &Entity,
        tilemap: &Tilemap,
        world: WorldTransform,
    ) -> Option<RenderQueueEntry> {
        if tilemap.tileset.as_os_str().is_empty() {
            return None;
        }
        let texture_id = self.load_texture(&tilemap.tileset)?;
        let image_size = self.texture_cache.get(&texture_id)?.dimensions;
        let tile = (tilemap.tile_size.0 as f32, tilemap.tile_size.1 as f32);
        let origin = (world.x, world.y);
        let zoom = self.camera.zoom.max(f32::MIN_POSITIVE);

        // The cells the viewport shows
        let world_min = self.camera.position;
        let world_max = (
            world_min.0 + self.viewport_size.0 / zoom,
            world_min.1 + self.viewport_size.1 / zoom,
        );
        let first = tilemap.cell_at(origin, world_min);
        let last = tilemap.cell_at(origin, world_max);
        // Half a texel in, so linear filtering doesn't blend in the
        // neighbouring tiles of the tileset (seams between tiles). Pixel art
        // isn't filtered: an inset would only halve the edge texels
        let texel = if self.pixel_art() { 0.0 } else { 0.5 };
        let inset = egui::vec2(
            texel / image_size.0.max(1) as f32,
            texel / image_size.1.max(1) as f32,
        );
        let tint = self.sprite_tint(entity);
        let layout = TileLayout {
            origin,
            tile,
            zoom,
            camera: self.camera,
            image_size,
            inset,
            tint,
        };
        let cells = ((first.0, last.0), (first.1, last.1));
        let tiles = if tilemap.has_animations() {
            let clock = self.tile_clock;
            tile_quads(tilemap, cells, &layout, |number| {
                tilemap.shown_tile(number, clock)
            })
        } else {
            tile_quads(tilemap, cells, &layout, |number| number)
        };
        if tiles.is_empty() {
            return None;
        }

        let (first_cell, (columns, rows)) = tilemap.grid_bounds()?;
        let screen_pos = self.camera.world_to_screen((
            origin.0 + first_cell.0 as f32 * tile.0,
            origin.1 + first_cell.1 as f32 * tile.1,
        ));
        Some(RenderQueueEntry {
            entity_id,
            texture_id,
            screen_pos,
            screen_size: (columns as f32 * tile.0 * zoom, rows as f32 * tile.1 * zoom),
            uv: FULL_UV,
            tint,
            rotation: 0.0,
            z: world.z,
            quads: Some(tiles),
            blend: self.blend_mode(entity),
            shader: self.sprite_shader(entity),
        })
    }

    /// The color an entity's sprite is multiplied by: its `tint` attribute
    /// (`#rrggbb` or `#rrggbbaa`, default white) faded by its `opacity`
    /// (0 to 1, default 1). An invalid tint is reported once and ignored.
    fn sprite_tint(&mut self, entity: &Entity) -> egui::Color32 {
        let tint = match entity.get_string("tint") {
            Some(text) => parse_color(text).unwrap_or_else(|e| {
                if self.reported.insert(text.to_string()) {
                    LOGGER.warning(format!("Entity '{}': {}", entity.name, e));
                }
                egui::Color32::WHITE
            }),
            None => egui::Color32::WHITE,
        };
        match entity.get_float("opacity") {
            Some(opacity) if opacity.is_finite() => tint.gamma_multiply(opacity.clamp(0.0, 1.0)),
            _ => tint,
        }
    }

    /// An entity's blend mode; an invalid `blend` is reported once and
    /// ignored.
    fn blend_mode(&mut self, entity: &Entity) -> BlendMode {
        effects::blend_of(entity).unwrap_or_else(|problem| {
            let message = format!("Entity '{}': {}", entity.name, problem);
            if self.reported.insert(message.clone()) {
                LOGGER.warning(message);
            }
            BlendMode::Alpha
        })
    }

    /// A path entities give (project-relative), as a file.
    fn asset(&mut self, path: &str) -> Arc<Path> {
        if let Some(file) = self.shader_paths.get(path) {
            return Arc::clone(file);
        }
        let file: Arc<Path> = Arc::from(crate::project::ProjectManager::resolve_asset_path(path));
        self.shader_paths
            .insert(path.to_string(), Arc::clone(&file));
        file
    }

    /// An entity's shader (its `shader` attribute) and the numbers it's
    /// given.
    fn sprite_shader(&mut self, entity: &Entity) -> Option<Box<SpriteShader>> {
        let path = entity
            .get_string(SHADER_ATTRIBUTE)
            .filter(|path| !path.trim().is_empty())?;
        Some(Box::new(SpriteShader {
            path: self.asset(path),
            params: effects::params(entity, &SHADER_PARAMS),
        }))
    }

    /// Draw with the GPU renderer, into egui's wgpu target (the window's;
    /// the editor and exported games give it), or with egui's painter
    /// (`None`, the default: tests, headless).
    pub fn set_gpu(&mut self, target: Option<GpuTarget>) {
        self.gpu = target.map(gpu::GpuState::new);
    }

    /// Whether [`paint_scene`](Self::paint_scene) draws with the GPU
    /// renderer.
    pub fn has_gpu(&self) -> bool {
        self.gpu.is_some()
    }

    /// Seconds the render clock has run (see
    /// [`advance_tile_animations`](Self::advance_tile_animations)): tile
    /// animations' time, and shaders'.
    pub fn clock(&self) -> f32 {
        self.tile_clock
    }

    /// A scene's lighting (its camera's `ambient_light`, and its entities
    /// with a `light_radius`, each at the center of its sprite or at its
    /// position) and post-processing (its camera's `post_...` attributes),
    /// on screen as `queue` (the scene's render queue) is. Nothing without
    /// the GPU renderer, the only one drawing them.
    pub fn scene_effects(&mut self, scene: &Scene, queue: &[RenderQueueEntry]) -> SceneEffects {
        let Some(camera) = (self.gpu.is_some())
            .then_some(scene.default_camera)
            .flatten()
            .and_then(|id| scene.get_entity(id).ok())
        else {
            return SceneEffects::default();
        };
        let post = effects::post_effects(camera, |path| self.asset(path));
        let ambient = match camera.get_string(AMBIENT_LIGHT) {
            // Empty: lighting is off (scripts turn it on by setting it)
            Some(text) if text.trim().is_empty() => None,
            Some(text) => match parse_color(text) {
                Ok(color) => Some(effects::rgb(color)),
                Err(problem) => {
                    let message =
                        format!("Camera '{}': {}: {}", camera.name, AMBIENT_LIGHT, problem);
                    if self.reported.insert(message.clone()) {
                        LOGGER.warning(message);
                    }
                    None
                }
            },
            None => None,
        };
        let scroll = self.parallax_scroll(scene);
        let lighting = ambient.map(|ambient| {
            let mut parents = ParentCache::default();
            let mut lights = Vec::new();
            for entity in scene.entities.values() {
                let Some(radius) =
                    effects::finite(entity, LIGHT_RADIUS).filter(|radius| *radius > 0.0)
                else {
                    continue;
                };
                if !scene.is_visible_cached(entity, &mut parents) {
                    continue;
                }
                let color = entity
                    .get_string(LIGHT_COLOR)
                    .and_then(|text| parse_color(text).ok())
                    .map_or([1.0; 3], effects::rgb);
                let intensity = effects::finite(entity, LIGHT_INTENSITY)
                    .unwrap_or(1.0)
                    .max(0.0);
                let sprite = queue
                    .iter()
                    .find(|entry| entry.entity_id == entity.id && entry.quads.is_none());
                let center = match sprite {
                    Some(entry) => (
                        entry.screen_pos.0 + entry.screen_size.0 / 2.0,
                        entry.screen_pos.1 + entry.screen_size.1 / 2.0,
                    ),
                    None => {
                        let world = scene.world_transform_cached(entity, &mut parents);
                        // Moved as its parallax layer is
                        let shift = scroll.map_or((0.0, 0.0), |scroll| {
                            parallax::parallax_shift(scene, entity, scroll)
                        });
                        self.camera
                            .world_to_screen((world.x + shift.0, world.y + shift.1))
                    }
                };
                lights.push(Light {
                    center,
                    radius: radius * self.camera.zoom,
                    color: color.map(|channel| channel * intensity),
                    outline: None,
                });
            }
            self.cast_shadows(scene, scroll, &mut lights);
            Lighting { ambient, lights }
        });
        SceneEffects { lighting, post }
    }

    /// Paint a scene's render queue: with the GPU renderer when there's one
    /// (blend modes, the game's shaders, lights, post-processing; see
    /// [`set_gpu`](Self::set_gpu)), else with egui's painter, which draws
    /// additive blending and leaves the other effects out.
    pub fn paint_scene(&mut self, painter: &egui::Painter, draw: &SceneDraw<'_>) {
        if self.paint_on_gpu(painter, draw) {
            return;
        }
        let ctx = painter.ctx().clone();
        paint_sprites(painter, draw.origin, draw.queue, |id| {
            self.egui_texture_id(&ctx, id)
        });
    }

    /// Project world-space collider outlines into viewport space, dropping
    /// the ones that can't be visible.
    pub fn render_colliders(&self, outlines: &[ColliderOutline]) -> Vec<ColliderOutline> {
        let zoom = self.camera.zoom;
        let (viewport_w, viewport_h) = self.viewport_size;
        outlines
            .iter()
            .filter_map(|outline| {
                let center = self.camera.world_to_screen(outline.center);
                let size = (outline.size.0 * zoom, outline.size.1 * zoom);
                // Bounding circle: correct for any rotation
                let radius = size.0.hypot(size.1) / 2.0;
                let visible = center.0 + radius >= 0.0
                    && center.0 - radius <= viewport_w
                    && center.1 + radius >= 0.0
                    && center.1 - radius <= viewport_h;
                visible.then_some(ColliderOutline {
                    center,
                    size,
                    ..*outline
                })
            })
            .collect()
    }

    /// The id egui draws a cached texture with, uploading it the first time
    /// (see [`get_egui_texture`](Self::get_egui_texture)): what painting a
    /// sprite needs, asked for every sprite, every frame. It doesn't copy the
    /// texture's handle, as every copy locks egui's texture manager, and
    /// again when it's dropped.
    pub fn egui_texture_id(
        &mut self,
        ctx: &egui::Context,
        texture_id: Uuid,
    ) -> Option<egui::TextureId> {
        match self.egui_textures.get(&texture_id) {
            Some(handle) => Some(handle.id()),
            None => self
                .get_egui_texture(ctx, texture_id)
                .map(|handle| handle.id()),
        }
    }

    /// Get (or lazily upload) the GPU texture for a cached texture ID.
    /// The upload happens only once; subsequent calls reuse the handle.
    /// Images larger than the GPU's maximum texture size are downscaled.
    pub fn get_egui_texture(
        &mut self,
        ctx: &egui::Context,
        texture_id: Uuid,
    ) -> Option<egui::TextureHandle> {
        if let Some(handle) = self.egui_textures.get(&texture_id) {
            return Some(handle.clone());
        }

        let info = self.texture_cache.get(&texture_id)?;
        let max_side = ctx.input(|i| i.max_texture_side) as u32;
        let image = color_image_within(info, max_side)?;
        let handle = ctx.load_texture(
            format!("texture_{}", texture_id),
            image,
            self.texture_options,
        );
        self.egui_textures.insert(texture_id, handle.clone());
        Some(handle)
    }

    pub fn update_viewport_size(&mut self, width: f32, height: f32) {
        self.viewport_size = (width, height);
    }

    pub fn get_viewport_size(&self) -> (f32, f32) {
        self.viewport_size
    }

    /// Clear all caches, remove the particles, restart tile animations and
    /// reset the camera.
    pub fn cleanup(&mut self) {
        self.clear_cache();
        self.clear_particles();
        self.reset_tile_animations();
        self.camera.reset();
    }

    /// Move animated tiles on by `dt` seconds (see
    /// [`Tilemap::set_tile_animation`]). Every tilemap's animations share
    /// this clock, so the cells of a tile animate together.
    pub fn advance_tile_animations(&mut self, dt: f32) {
        if dt.is_finite() && dt > 0.0 {
            self.tile_clock += dt;
        }
    }

    /// Show animated tiles at their first frame again.
    pub fn reset_tile_animations(&mut self) {
        self.tile_clock = 0.0;
    }

    /// Forget one image, e.g. after its file changed on disk.
    pub fn unload_texture(&mut self, path: &Path) {
        let texture_id = Self::path_to_uuid(path);
        self.texture_cache.remove(&texture_id);
        self.egui_textures.remove(&texture_id);
        self.failed_textures.remove(&texture_id);
        if let Some(gpu) = &mut self.gpu {
            gpu.sent.remove(&texture_id);
        }
    }

    /// Forget all decoded images and GPU textures; they are reloaded from
    /// disk on the next render.
    pub fn clear_cache(&mut self) {
        atlas::forget_atlases();
        self.texture_cache.clear();
        self.egui_textures.clear();
        self.failed_textures.clear();
        self.texture_ids.clear();
        self.shader_paths.clear();
        if let Some(gpu) = &mut self.gpu {
            gpu.sent.clear();
        }
    }

    /// Bytes of decoded image data held in the cache.
    pub fn get_memory_usage(&self) -> usize {
        self.texture_cache.values().map(|tex| tex.data.len()).sum()
    }

    pub fn get_texture_info(&self, texture_id: &Uuid) -> Option<&TextureInfo> {
        self.texture_cache.get(texture_id)
    }

    /// Grid lines in screen space, aligned to world coordinates so the grid
    /// sticks to the world at any camera position and zoom. Lines are a grid
    /// size apart (see [`set_grid_size`](Self::set_grid_size)), or a power
    /// of two times that while zoomed out, so they never get denser than
    /// ~24 px on screen.
    pub fn get_grid_lines(&self) -> Vec<((f32, f32), (f32, f32))> {
        let mut lines = Vec::new();
        let zoom = self.camera.zoom.max(0.0001);

        // Cells of the grid size, merged while zoomed out until lines are at
        // least 24 px apart
        let mut spacing = self.grid_size;
        while spacing * zoom < 24.0 {
            spacing *= 2.0;
        }

        let (width, height) = self.viewport_size;
        let world_min = self.camera.position;
        let world_max = (world_min.0 + width / zoom, world_min.1 + height / zoom);

        let mut x = (world_min.0 / spacing).floor() * spacing;
        while x <= world_max.0 {
            let sx = (x - world_min.0) * zoom;
            lines.push(((sx, 0.0), (sx, height)));
            x += spacing;
        }

        let mut y = (world_min.1 / spacing).floor() * spacing;
        while y <= world_max.1 {
            let sy = (y - world_min.1) * zoom;
            lines.push(((0.0, sy), (width, sy)));
            y += spacing;
        }

        lines
    }

    /// The four edges, in screen space, of the frame the scene's default
    /// camera shows (see [`game_view`]).
    pub fn get_game_camera_bounds(&self, scene: &Scene) -> Vec<((f32, f32), (f32, f32))> {
        let Some(camera) = scene
            .default_camera
            .and_then(|id| scene.get_entity(id).ok())
        else {
            return Vec::new();
        };
        let zoom = camera.get_camera_zoom();
        if zoom <= 0.0 {
            return Vec::new();
        }
        let center = scene.world_transform_of(camera);
        let (x, y) = (center.x, center.y);
        let half_w = camera.get_camera_width() / zoom / 2.0;
        let half_h = camera.get_camera_height() / zoom / 2.0;

        let top_left = self.camera.world_to_screen((x - half_w, y - half_h));
        let top_right = self.camera.world_to_screen((x + half_w, y - half_h));
        let bottom_left = self.camera.world_to_screen((x - half_w, y + half_h));
        let bottom_right = self.camera.world_to_screen((x + half_w, y + half_h));

        vec![
            (top_left, top_right),
            (bottom_left, bottom_right),
            (top_left, bottom_left),
            (top_right, bottom_right),
        ]
    }
}

/// The texture as an egui image no larger than `max_side` on either side.
fn color_image_within(info: &TextureInfo, max_side: u32) -> Option<egui::ColorImage> {
    let (width, height) = info.dimensions;
    if width <= max_side && height <= max_side {
        return Some(egui::ColorImage::from_rgba_unmultiplied(
            [width as usize, height as usize],
            &info.data,
        ));
    }
    let image = image::RgbaImage::from_raw(width, height, info.data.clone())?;
    let resized = image::DynamicImage::ImageRgba8(image)
        .resize(max_side, max_side, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let size = [resized.width() as usize, resized.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(
        size,
        resized.as_raw(),
    ))
}

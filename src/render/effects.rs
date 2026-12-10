//! Effects beyond plain sprites, read from attributes: how a sprite blends
//! with what's under it, a shader of the game's own for a sprite, 2D lights
//! against an ambient light, and post-processing of the whole frame. The
//! GPU renderer (see `gpu`) draws them all; the egui fallback, the blend
//! modes it can.

use std::path::Path;
use std::sync::Arc;

use crate::scene::Entity;

/// Attribute choosing a sprite's [`BlendMode`] by name.
pub const BLEND_ATTRIBUTE: &str = "blend";
/// Attribute naming a sprite's shader file (`.wgsl`, project-relative).
pub const SHADER_ATTRIBUTE: &str = "shader";
/// Attributes holding the four numbers a sprite's shader is given.
pub const SHADER_PARAMS: [&str; 4] = [
    "shader_param1",
    "shader_param2",
    "shader_param3",
    "shader_param4",
];
/// An entity with this attribute above 0 is a light that far around it, in
/// world units.
pub const LIGHT_RADIUS: &str = "light_radius";
/// A light's color (`#rrggbb`, white by default).
pub const LIGHT_COLOR: &str = "light_color";
/// A light's strength (1 by default).
pub const LIGHT_INTENSITY: &str = "light_intensity";
/// The camera's ambient light (`#rrggbb`): with it, the scene is lit, dark
/// where neither it nor a light reaches.
pub const AMBIENT_LIGHT: &str = "ambient_light";

/// The camera's post-processing attributes, in the order their effects
/// apply: pixelate (pixel size), bloom (strength, and the brightness it
/// starts at), color (brightness, contrast, saturation), a shader of the
/// game's (file, four numbers), vignette (strength).
pub const POST_PIXELATE: &str = "post_pixelate";
pub const POST_BLOOM: &str = "post_bloom";
pub const POST_BLOOM_THRESHOLD: &str = "post_bloom_threshold";
pub const POST_BRIGHTNESS: &str = "post_brightness";
pub const POST_CONTRAST: &str = "post_contrast";
pub const POST_SATURATION: &str = "post_saturation";
pub const POST_SHADER: &str = "post_shader";
pub const POST_PARAMS: [&str; 4] = ["post_param1", "post_param2", "post_param3", "post_param4"];
pub const POST_VIGNETTE: &str = "post_vignette";

/// Where bloom starts unless `post_bloom_threshold` says otherwise: the
/// brightest part of what's drawn.
pub const DEFAULT_BLOOM_THRESHOLD: f32 = 0.7;

/// How a sprite's colors combine with what's drawn under it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BlendMode {
    /// It covers what's under it as far as it's opaque.
    #[default]
    Alpha,
    /// It adds its light to what's under it: glows, fire, lasers.
    Add,
    /// It darkens what's under it by its colors: shadows, tinted glass.
    Multiply,
    /// It lightens what's under it, never past white: soft light, fog.
    Screen,
}

/// The names the `blend` attribute takes, in [`BlendMode`] order.
pub const BLEND_MODES: [&str; 4] = ["alpha", "add", "multiply", "screen"];

impl BlendMode {
    /// A blend mode by its name in [`BLEND_MODES`].
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "alpha" => Self::Alpha,
            "add" => Self::Add,
            "multiply" => Self::Multiply,
            "screen" => Self::Screen,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        BLEND_MODES[self as usize]
    }
}

/// A shader of the game's own a sprite is drawn with, and the four numbers
/// it's given.
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteShader {
    /// The shader file, absolute.
    pub path: Arc<Path>,
    pub params: [f32; 4],
}

/// A light on screen, in points from the viewport's top-left corner like
/// the render queue.
#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    pub center: (f32, f32),
    pub radius: f32,
    /// Its color times its intensity.
    pub color: [f32; 3],
    /// Where it reaches when occluders block it (see
    /// [`CASTS_SHADOW`](super::CASTS_SHADOW)): the corners of the outline
    /// of what it lights, by angle around its center, within the square
    /// `radius` around it. `None`: its whole disc.
    pub outline: Option<Vec<(f32, f32)>>,
}

/// A scene's lighting: what's drawn is multiplied by the ambient light
/// plus the lights it's in.
#[derive(Clone, Debug, PartialEq)]
pub struct Lighting {
    pub ambient: [f32; 3],
    pub lights: Vec<Light>,
}

/// One step of post-processing, applied to the whole frame.
#[derive(Clone, Debug, PartialEq)]
pub enum PostEffect {
    /// Big pixels, `size` camera frame pixels wide.
    Pixelate { size: f32 },
    /// What's brighter than `threshold` (0 to 1) glows: blurred and added,
    /// times `strength`.
    Bloom { strength: f32, threshold: f32 },
    /// Brightness added (0 keeps it), contrast and saturation multiplied (1
    /// keeps them; saturation 0 is grayscale).
    Color {
        brightness: f32,
        contrast: f32,
        saturation: f32,
    },
    /// A shader of the game's own, given four numbers.
    Shader { path: Arc<Path>, params: [f32; 4] },
    /// Edges darkened, `strength` from 0 to 1.
    Vignette { strength: f32 },
}

/// An entity's blend mode (its `blend` attribute; alpha without it), or
/// what's wrong with the attribute.
pub(crate) fn blend_of(entity: &Entity) -> Result<BlendMode, String> {
    match entity.get_string(BLEND_ATTRIBUTE) {
        None => Ok(BlendMode::Alpha),
        Some(name) => BlendMode::parse(name.trim()).ok_or_else(|| {
            format!(
                "blend is {}, got {:?}",
                BLEND_MODES
                    .iter()
                    .map(|name| format!("\"{}\"", name))
                    .collect::<Vec<_>>()
                    .join(", "),
                name
            )
        }),
    }
}

/// A float attribute when it's a finite number.
pub(crate) fn finite(entity: &Entity, name: &str) -> Option<f32> {
    entity.get_float(name).filter(|value| value.is_finite())
}

/// Four float attributes, 0 where missing.
pub(crate) fn params(entity: &Entity, names: &[&str; 4]) -> [f32; 4] {
    names.map(|name| finite(entity, name).unwrap_or(0.0))
}

/// The camera's post-processing chain, in order; `resolve` gives the file
/// of a shader attribute's path.
pub(crate) fn post_effects(
    camera: &Entity,
    mut resolve: impl FnMut(&str) -> Arc<Path>,
) -> Vec<PostEffect> {
    let mut chain = Vec::new();
    if let Some(size) = finite(camera, POST_PIXELATE).filter(|size| *size > 1.0) {
        chain.push(PostEffect::Pixelate { size });
    }
    if let Some(strength) = finite(camera, POST_BLOOM).filter(|strength| *strength > 0.0) {
        let threshold = finite(camera, POST_BLOOM_THRESHOLD)
            .unwrap_or(DEFAULT_BLOOM_THRESHOLD)
            .clamp(0.0, 1.0);
        chain.push(PostEffect::Bloom {
            strength,
            threshold,
        });
    }
    let brightness = finite(camera, POST_BRIGHTNESS).unwrap_or(0.0);
    let contrast = finite(camera, POST_CONTRAST).unwrap_or(1.0).max(0.0);
    let saturation = finite(camera, POST_SATURATION).unwrap_or(1.0).max(0.0);
    if (brightness, contrast, saturation) != (0.0, 1.0, 1.0) {
        chain.push(PostEffect::Color {
            brightness,
            contrast,
            saturation,
        });
    }
    if let Some(path) = camera
        .get_string(POST_SHADER)
        .filter(|path| !path.trim().is_empty())
    {
        chain.push(PostEffect::Shader {
            path: resolve(path),
            params: params(camera, &POST_PARAMS),
        });
    }
    if let Some(strength) = finite(camera, POST_VIGNETTE).filter(|strength| *strength > 0.0) {
        chain.push(PostEffect::Vignette {
            strength: strength.min(1.0),
        });
    }
    chain
}

/// A color's channels from 0 to 1.
pub(crate) fn rgb(color: egui::Color32) -> [f32; 3] {
    [color.r(), color.g(), color.b()].map(|channel| channel as f32 / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{AttributeValue, Scene};

    #[test]
    fn test_blend_modes_go_by_name() {
        for (index, name) in BLEND_MODES.iter().enumerate() {
            let mode = BlendMode::parse(name).unwrap();
            assert_eq!((mode as usize, mode.name()), (index, *name));
        }
        assert_eq!(BlendMode::parse("Add"), None);
    }

    #[test]
    fn test_post_effects_come_in_order_from_the_camera() {
        let mut scene = Scene::new("post").unwrap();
        let camera = scene.default_camera.unwrap();
        let camera = scene.get_entity_mut(camera).unwrap();
        let none = post_effects(camera, |path| Arc::from(Path::new(path)));
        assert!(none.is_empty(), "nothing set, nothing done: {:?}", none);
        for (name, value) in [
            (POST_VIGNETTE, AttributeValue::Float(2.0)),
            (POST_SATURATION, AttributeValue::Float(0.0)),
            (POST_BLOOM, AttributeValue::Integer(1)),
            (POST_PIXELATE, AttributeValue::Float(4.0)),
            (POST_SHADER, AttributeValue::String("wave.wgsl".into())),
            (POST_PARAMS[1], AttributeValue::Float(0.5)),
        ] {
            camera.set_or_create_attribute(name, value).unwrap();
        }
        let chain = post_effects(camera, |path| Arc::from(Path::new("/game").join(path)));
        assert_eq!(
            chain,
            vec![
                PostEffect::Pixelate { size: 4.0 },
                PostEffect::Bloom {
                    strength: 1.0,
                    threshold: DEFAULT_BLOOM_THRESHOLD
                },
                PostEffect::Color {
                    brightness: 0.0,
                    contrast: 1.0,
                    saturation: 0.0
                },
                PostEffect::Shader {
                    path: Arc::from(Path::new("/game/wave.wgsl")),
                    params: [0.0, 0.5, 0.0, 0.0]
                },
                PostEffect::Vignette { strength: 1.0 },
            ]
        );
    }
}

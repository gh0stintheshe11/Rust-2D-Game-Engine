//! Built-in entity templates.

use super::{AttributeType, AttributeValue, Entity};

/// Attributes of the "Physics" template, added on top of the base `x`/`y`/`z`.
///
/// Used by the editor's "Create → Physics" item and by the
/// `create_physical_entity` script binding.
pub const PHYSICS_ATTRIBUTES: &[(&str, AttributeType, AttributeValue)] = &[
    (
        "position",
        AttributeType::Vector2,
        AttributeValue::Vector2(0.0, 0.0),
    ),
    (
        "is_movable",
        AttributeType::Boolean,
        AttributeValue::Boolean(true),
    ),
    (
        "has_gravity",
        AttributeType::Boolean,
        AttributeValue::Boolean(true),
    ),
    (
        "creates_gravity",
        AttributeType::Boolean,
        AttributeValue::Boolean(false),
    ),
    (
        "has_collision",
        AttributeType::Boolean,
        AttributeValue::Boolean(true),
    ),
    ("friction", AttributeType::Float, AttributeValue::Float(0.5)),
    (
        "restitution",
        AttributeType::Float,
        AttributeValue::Float(0.0),
    ),
    ("density", AttributeType::Float, AttributeValue::Float(1.0)),
    (
        "can_rotate",
        AttributeType::Boolean,
        AttributeValue::Boolean(true),
    ),
];

impl Entity {
    /// Add every attribute of the "Physics" template the entity doesn't have
    /// yet. Existing attributes keep their current values.
    pub fn add_physics_attributes(&mut self) {
        for (name, data_type, value) in PHYSICS_ATTRIBUTES {
            // Only fails when the attribute already exists, which is fine
            let _ = self.create_attribute(name, data_type.clone(), value.clone());
        }
    }

    /// Whether the entity has every attribute of `preset`.
    pub fn has_preset(&self, preset: &AttributePreset) -> bool {
        preset
            .attributes
            .iter()
            .all(|(name, _)| self.attribute(name).is_some())
    }

    /// Add the attributes of `preset` the entity doesn't have yet, with the
    /// preset's values; existing attributes keep theirs. Returns how many
    /// were added.
    pub fn apply_preset(&mut self, preset: &AttributePreset) -> usize {
        preset
            .attributes
            .iter()
            .filter(|(name, value)| {
                self.attribute(name).is_none()
                    && self
                        .create_attribute(name, value.data_type(), value.clone())
                        .is_ok()
            })
            .count()
    }
}

/// A set of optional attributes that turns on an engine feature, such as a
/// trigger zone or a sprite sheet animation, with working default values.
/// The editor's inspector offers them, so the attribute names and types
/// don't have to be looked up.
#[derive(Clone, Debug, PartialEq)]
pub struct AttributePreset {
    /// The feature area: "Physics", "Sprite", "Animation", "Effects" or
    /// "Camera" (the scene's camera's).
    pub group: &'static str,
    pub name: &'static str,
    /// One line on what the attributes do.
    pub description: &'static str,
    pub attributes: Vec<(&'static str, AttributeValue)>,
}

/// Every attribute preset, grouped, in the order the editor lists them.
pub fn attribute_presets() -> Vec<AttributePreset> {
    use AttributeValue::{Boolean, Float, Integer, Vector2};
    let text = |value: &str| AttributeValue::String(value.to_string());
    let preset = |group, name, description, attributes| AttributePreset {
        group,
        name,
        description,
        attributes,
    };
    vec![
        preset(
            "Physics",
            "Physics body",
            "Moves, collides and falls with gravity",
            vec![
                ("is_movable", Boolean(true)),
                ("has_gravity", Boolean(true)),
                ("has_collision", Boolean(true)),
                ("can_rotate", Boolean(true)),
                ("friction", Float(0.5)),
                ("restitution", Float(0.0)),
                ("density", Float(1.0)),
            ],
        ),
        preset(
            "Physics",
            "Static body",
            "A fixed obstacle: walls, floors, platforms",
            vec![
                ("is_movable", Boolean(false)),
                ("has_collision", Boolean(true)),
            ],
        ),
        preset(
            "Physics",
            "Kinematic body",
            "Moved only by scripts (set_velocity); pushes bodies without being pushed",
            vec![
                ("is_kinematic", Boolean(true)),
                ("has_collision", Boolean(true)),
            ],
        ),
        preset(
            "Physics",
            "Character",
            "Walks and jumps: moved by its velocity (set_velocity) and gravity, it stands on the \
             ground (is_on_floor), walks slopes up to max_slope, and stops at walls",
            vec![
                ("is_character", Boolean(true)),
                ("has_gravity", Boolean(true)),
                ("has_collision", Boolean(true)),
                ("max_slope", Float(crate::physics::DEFAULT_MAX_SLOPE)),
            ],
        ),
        preset(
            "Physics",
            "Trigger zone",
            "Reports overlaps to on_collision / on_collision_end without blocking",
            vec![
                ("has_collision", Boolean(true)),
                ("is_sensor", Boolean(true)),
            ],
        ),
        preset(
            "Physics",
            "Collision layers",
            "Its layer (1 to 32) and the layers it collides with (\"1,3\"; empty for all)",
            vec![("collision_layer", Integer(1)), ("collides_with", text(""))],
        ),
        preset(
            "Physics",
            "Collider size",
            "The body's size in world units, instead of the image's",
            vec![
                ("collider_width", Float(32.0)),
                ("collider_height", Float(32.0)),
            ],
        ),
        preset(
            "Physics",
            "Circle collider",
            "A round body that fits inside the body size",
            vec![("collider_shape", text("circle"))],
        ),
        preset(
            "Physics",
            "Rounded collider",
            "Rounded corners, which glide onto slopes and over bumps: for characters",
            vec![("collider_shape", text("rounded"))],
        ),
        preset(
            "Physics",
            "Gravity scale",
            "Multiplies the global gravity for this body",
            vec![("gravity_scale", Float(1.0))],
        ),
        preset(
            "Physics",
            "Gravity field",
            "Attracts bodies with has_gravity (strength / distance²)",
            vec![
                ("creates_gravity", Boolean(true)),
                (
                    "gravity_strength",
                    Float(crate::physics::DEFAULT_GRAVITY_FIELD_STRENGTH),
                ),
            ],
        ),
        preset(
            "Physics",
            "Hinge joint",
            "Turns around its middle (or joint_x, joint_y from its top-left), held to the \
             world or to the entity joint_to names: doors, wheels, pendulums",
            vec![("joint", text("hinge")), ("joint_to", text(""))],
        ),
        preset(
            "Physics",
            "Slider joint",
            "Moves along joint_angle (0 to the right, 90 down), from joint_min to joint_max \
             of where it starts, without turning: lifts, pistons",
            vec![
                ("joint", text("slider")),
                ("joint_to", text("")),
                ("joint_angle", Float(90.0)),
                ("joint_min", Float(-100.0)),
                ("joint_max", Float(0.0)),
            ],
        ),
        preset(
            "Physics",
            "Rope",
            "Never farther than its length (joint_length, or as placed) from its other end, \
             joint_to_x, joint_to_y away: on the entity joint_to names, or in the world",
            vec![
                ("joint", text("rope")),
                ("joint_to", text("")),
                ("joint_to_x", Float(0.0)),
                ("joint_to_y", Float(-100.0)),
            ],
        ),
        preset(
            "Physics",
            "Spring",
            "Pulled back toward its length (joint_length, or as placed) from its other end, \
             joint_to_x, joint_to_y away, bouncing (joint_stiffness, joint_damping)",
            vec![
                ("joint", text("spring")),
                ("joint_to", text("")),
                ("joint_to_x", Float(0.0)),
                ("joint_to_y", Float(-100.0)),
                (
                    "joint_stiffness",
                    Float(crate::physics::DEFAULT_SPRING_STIFFNESS),
                ),
                (
                    "joint_damping",
                    Float(crate::physics::DEFAULT_SPRING_DAMPING),
                ),
            ],
        ),
        preset(
            "Physics",
            "Weld",
            "Glued, where they are, to the entity joint_to names",
            vec![("joint", text("weld")), ("joint_to", text(""))],
        ),
        preset(
            "Physics",
            "Joint motor",
            "Turns its hinge at joint_motor_speed degrees per second (moves its slider, \
             units per second); scripts change it with set_joint_motor",
            vec![("joint_motor_speed", Float(90.0))],
        ),
        preset(
            "Sprite",
            "Scale",
            "Multiplies the sprite's size (and its body's)",
            vec![("scale", Vector2(1.0, 1.0))],
        ),
        preset(
            "Sprite",
            "Rotation",
            "Turns the sprite around its center, in degrees",
            vec![("rotation", Float(0.0))],
        ),
        preset(
            "Sprite",
            "Mirror",
            "Flips the image horizontally (flip_x) or vertically (flip_y)",
            vec![("flip_x", Boolean(false)), ("flip_y", Boolean(false))],
        ),
        preset(
            "Sprite",
            "Opacity",
            "1 is opaque, 0 invisible",
            vec![("opacity", Float(1.0))],
        ),
        preset(
            "Sprite",
            "Tint",
            "Multiplies the image's colors: \"#rrggbb\" or \"#rrggbbaa\"",
            vec![("tint", text("#ffffff"))],
        ),
        preset(
            "Sprite",
            "Blend mode",
            "How the sprite (or tilemap, or particles) combines with what's under it: \
             \"alpha\", \"add\" (glows, fire), \"multiply\" (shadows) or \"screen\"",
            vec![("blend", text("add"))],
        ),
        preset(
            "Sprite",
            "Parallax",
            "A layer of depth: as the camera moves, it moves across the screen parallax times as \
             far as the scene (x and y), less far away (0.5 half as far, 0 not at all: the sky), \
             farther in front (1.5); its children move with it",
            vec![("parallax", Vector2(0.5, 0.5))],
        ),
        preset(
            "Sprite",
            "Repeat",
            "Repeats the image side by side across the whole view, horizontally (repeat_x) and \
             vertically (repeat_y): an endless background",
            vec![("repeat_x", Boolean(true)), ("repeat_y", Boolean(false))],
        ),
        preset(
            "Animation",
            "Sprite sheet",
            "Shows one frame of a grid of frame_size cells",
            vec![("frame_size", Vector2(32.0, 32.0)), ("frame", Integer(0))],
        ),
        preset(
            "UI",
            "Panel",
            "A rectangle of the game's UI, laid out in the camera frame (x, y from its top-left \
             corner, or a UI parent's); UI elements put under it go with it",
            vec![
                ("ui", text("panel")),
                ("ui_size", Vector2(320.0, 200.0)),
                ("color", text("#10182ce0")),
                ("radius", Float(12.0)),
            ],
        ),
        preset(
            "UI",
            "Label",
            "Text of the game's UI, in the camera frame; scripts set its text",
            vec![
                ("ui", text("label")),
                ("ui_size", Vector2(200.0, 40.0)),
                ("text", text("Label")),
                ("text_size", Float(22.0)),
                ("align", text("left")),
            ],
        ),
        preset(
            "UI",
            "Button",
            "A button of the game's UI: clicked (or pressed with Enter or gamepad A while it has \
             the focus), it calls its scripts' on_click(scene_id, entity_id), and ui_clicked \
             says so",
            vec![
                ("ui", text("button")),
                ("ui_size", Vector2(180.0, 50.0)),
                ("text", text("Button")),
                ("text_size", Float(24.0)),
                ("default", Boolean(false)),
            ],
        ),
        preset(
            "UI",
            "Image",
            "The entity's image in the game's UI, at its ui_size",
            vec![("ui", text("image")), ("ui_size", Vector2(64.0, 64.0))],
        ),
        preset(
            "UI",
            "Bar",
            "A bar of the game's UI filled value (0 to 1) of the way: health, progress",
            vec![
                ("ui", text("bar")),
                ("ui_size", Vector2(200.0, 18.0)),
                ("value", Float(0.75)),
                ("accent", text("#e04848")),
            ],
        ),
        preset(
            "Animation",
            "Atlas sprite",
            "Shows a frame of a texture atlas (a packer's JSON: choose it in the inspector), \
             at its whole size however its transparent edges were trimmed",
            vec![("atlas", text("")), ("frame", Integer(0))],
        ),
        preset(
            "Animation",
            "Animation",
            "Plays sprite sheet frames (\"0-3\") while the game runs",
            vec![
                ("frame_size", Vector2(32.0, 32.0)),
                ("frame", Integer(0)),
                ("animation", text("0-3")),
                ("animation_fps", Float(10.0)),
                ("animation_loop", Boolean(true)),
            ],
        ),
        preset(
            "Effects",
            "Particles",
            "Gives off particles (sparks, smoke, dust, rain); its image, if any, is their texture",
            crate::render::ParticleSettings::default().attributes(),
        ),
        preset(
            "Effects",
            "Light",
            "Lights what's around it, light_radius world units far, once the camera has an \
             ambient light",
            vec![
                ("light_radius", Float(200.0)),
                ("light_color", text("#ffe8c0")),
                ("light_intensity", Float(1.0)),
            ],
        ),
        preset(
            "Effects",
            "Shadow caster",
            "Blocks lights: it's lit, and its shadow falls behind it (its rectangle; a \
             tilemap's solid tiles and slopes)",
            vec![("casts_shadow", Boolean(true))],
        ),
        preset(
            "Effects",
            "Shader",
            "Draws the sprite with a WGSL file of the project that defines \
             fn fragment(input: SpriteInput) -> vec4<f32>, given shader_param1 to 4",
            vec![
                ("shader", text("assets/shaders/sprite.wgsl")),
                ("shader_param1", Float(0.0)),
                ("shader_param2", Float(0.0)),
                ("shader_param3", Float(0.0)),
                ("shader_param4", Float(0.0)),
            ],
        ),
        preset(
            "Camera",
            "Ambient light",
            "Lights the scene: what no light reaches is dark as this color",
            vec![("ambient_light", text("#303848"))],
        ),
        preset(
            "Camera",
            "Bloom",
            "Bright parts glow: what's brighter than the threshold (0 to 1) is blurred and added",
            vec![
                ("post_bloom", Float(0.6)),
                ("post_bloom_threshold", Float(0.7)),
            ],
        ),
        preset(
            "Camera",
            "Color grading",
            "Brightness added, contrast and saturation multiplied (saturation 0: grayscale)",
            vec![
                ("post_brightness", Float(0.0)),
                ("post_contrast", Float(1.1)),
                ("post_saturation", Float(1.2)),
            ],
        ),
        preset(
            "Camera",
            "Pixelate",
            "Big pixels, post_pixelate camera pixels wide",
            vec![("post_pixelate", Float(4.0))],
        ),
        preset(
            "Camera",
            "Vignette",
            "Darkens the frame's edges, 0 to 1",
            vec![("post_vignette", Float(0.4))],
        ),
        preset(
            "Camera",
            "Post shader",
            "Runs a WGSL file of the project over the whole frame, defining \
             fn post(input: PostInput) -> vec4<f32>, given post_param1 to 4",
            vec![
                ("post_shader", text("assets/shaders/post.wgsl")),
                ("post_param1", Float(0.0)),
                ("post_param2", Float(0.0)),
                ("post_param3", Float(0.0)),
                ("post_param4", Float(0.0)),
            ],
        ),
    ]
}

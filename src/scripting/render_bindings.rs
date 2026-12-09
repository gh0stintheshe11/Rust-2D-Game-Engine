use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Table, Value};

use super::{LuaScripting, parse_uuid};
use crate::project::ProjectManager;
use crate::render::{
    HudItem, HudText, MAX_BURST, MAX_PARTICLES, ParticleBurst, TextAlign, parse_color, parse_frames,
};
use crate::scene::{AttributeValue, SceneManager};

/// Font height of `draw_text` when no `size` is given, in camera frame
/// pixels.
const DEFAULT_TEXT_SIZE: f32 = 24.0;

fn draw_text_error(message: String) -> mlua::Error {
    mlua::Error::external(format!("draw_text: {}", message))
}

/// A text as `draw_text` draws it unless its options say otherwise.
fn new_text(text: String) -> HudText {
    HudText {
        text,
        position: (0.0, 0.0),
        size: DEFAULT_TEXT_SIZE,
        color: egui::Color32::WHITE,
        align: TextAlign::Left,
        font: None,
    }
}

fn emit_particles_error(message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::external(format!("emit_particles: {}", message))
}

/// Read `draw_text`'s options table into `text`: `size` (number > 0),
/// `color` ("#rrggbb" or "#rrggbbaa"), `align` ("left", "center" or
/// "right"), `font` (a font file of the project) and `world` (true: drawn in
/// the world). Returns whether it's drawn in the world. `measure_text`
/// reads `size` and `font` only (`function` names it in errors). Unknown
/// options are errors, so typos don't go unnoticed.
///
/// This runs before the frame's drawings are borrowed: reading a table can
/// run Lua code through metamethods.
fn apply_options(function: &str, text: &mut HudText, options: &Table) -> mlua::Result<bool> {
    let error = |message: String| mlua::Error::external(format!("{}: {}", function, message));
    let measuring = function == "measure_text";
    let mut world = false;
    for pair in options.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = key else {
            return Err(error(format!(
                "option names must be strings, got a {}",
                key.type_name()
            )));
        };
        match (key.to_str()?.as_ref(), value) {
            ("size", Value::Number(size)) => text.size = size_arg(function, size as f32)?,
            ("size", Value::Integer(size)) => text.size = size_arg(function, size as f32)?,
            ("font", Value::String(font)) => {
                text.font = Some(ProjectManager::resolve_asset_path(&font.to_str()?))
            }
            ("color", Value::String(color)) if !measuring => {
                text.color = parse_color(&color.to_str()?).map_err(error)?
            }
            ("align", Value::String(align)) if !measuring => {
                text.align = match align.to_str()?.as_ref() {
                    "left" => TextAlign::Left,
                    "center" => TextAlign::Center,
                    "right" => TextAlign::Right,
                    other => {
                        return Err(error(format!(
                            "align must be \"left\", \"center\" or \"right\", got \"{}\"",
                            other
                        )));
                    }
                }
            }
            ("world", Value::Boolean(in_world)) if !measuring => world = in_world,
            (name @ ("size" | "font"), other) => {
                return Err(error(format!(
                    "{} has the wrong type ({})",
                    name,
                    other.type_name()
                )));
            }
            (name @ ("color" | "align" | "world"), other) if !measuring => {
                return Err(error(format!(
                    "{} has the wrong type ({})",
                    name,
                    other.type_name()
                )));
            }
            (unknown, _) => {
                let expected = if measuring {
                    "size or font"
                } else {
                    "size, color, align, font or world"
                };
                return Err(error(format!(
                    "unknown option '{}' (expected {})",
                    unknown, expected
                )));
            }
        }
    }
    Ok(world)
}

fn size_arg(function: &str, size: f32) -> mlua::Result<f32> {
    if size.is_finite() && size > 0.0 {
        Ok(size)
    } else {
        Err(mlua::Error::external(format!(
            "{}: size must be a number > 0, got {}",
            function, size
        )))
    }
}

fn play_animation_error(message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::external(format!("play_animation: {}", message))
}

/// `play_animation`'s options.
#[derive(Default)]
struct AnimationOptions {
    fps: Option<f32>,
    looping: Option<bool>,
    restart: bool,
}

/// Read `play_animation`'s options table: `fps` (number > 0), `loop` and
/// `restart` (booleans). Unknown options are errors. Runs before the scene
/// is borrowed: reading a table can run Lua code through metamethods.
fn animation_options(options: Option<&Table>) -> mlua::Result<AnimationOptions> {
    let mut parsed = AnimationOptions::default();
    let Some(options) = options else {
        return Ok(parsed);
    };
    for pair in options.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = key else {
            return Err(play_animation_error(format!(
                "option names must be strings, got a {}",
                key.type_name()
            )));
        };
        let fps = match value {
            Value::Number(fps) => Some(fps as f32),
            Value::Integer(fps) => Some(fps as f32),
            _ => None,
        };
        match (key.to_str()?.as_ref(), value) {
            ("fps", _) => match fps.filter(|fps| fps.is_finite() && *fps > 0.0) {
                Some(fps) => parsed.fps = Some(fps),
                None => return Err(play_animation_error("fps must be a number > 0")),
            },
            ("loop", Value::Boolean(looping)) => parsed.looping = Some(looping),
            ("restart", Value::Boolean(restart)) => parsed.restart = restart,
            (name @ ("loop" | "restart"), other) => {
                return Err(play_animation_error(format!(
                    "{} must be true or false, got a {}",
                    name,
                    other.type_name()
                )));
            }
            (unknown, _) => {
                return Err(play_animation_error(format!(
                    "unknown option '{}' (expected fps, loop or restart)",
                    unknown
                )));
            }
        }
    }
    Ok(parsed)
}

impl LuaScripting {
    pub(crate) fn register_render_bindings(
        &mut self,
        scene_manager: &Rc<RefCell<SceneManager>>,
    ) -> Result<(), mlua::Error> {
        let globals = self.lua.globals();

        // draw_text(text, x, y [, {size = 24, color = "#ffffff", align =
        // "left", font = "assets/fonts/...", world = false}]): draw text for
        // the current frame, over the game (positions and sizes in camera
        // frame pixels) or in the world; numbers are converted to text
        let hud = Rc::clone(&self.hud);
        let world_hud = Rc::clone(&self.world_hud);
        let draw_text = self.lua.create_function(
            move |_, (text, x, y, options): (String, f32, f32, Option<Table>)| {
                if !x.is_finite() || !y.is_finite() {
                    return Err(draw_text_error(format!(
                        "the position must be finite, got ({}, {})",
                        x, y
                    )));
                }
                let mut hud_text = new_text(text);
                hud_text.position = (x, y);
                let in_world = match &options {
                    Some(options) => apply_options("draw_text", &mut hud_text, options)?,
                    None => false,
                };
                let drawings = if in_world { &world_hud } else { &hud };
                drawings.borrow_mut().push(HudItem::Text(hud_text));
                Ok(())
            },
        )?;
        globals.set("draw_text", draw_text)?;

        // measure_text(text [, {size = 24, font = "..."}]) -> width, height:
        // how big draw_text draws it, in the same units
        let context = Rc::clone(&self.egui_context);
        let fonts = Rc::clone(&self.fonts);
        let measure_text =
            self.lua
                .create_function(move |_, (text, options): (String, Option<Table>)| {
                    let mut measured = new_text(text);
                    if let Some(options) = &options {
                        apply_options("measure_text", &mut measured, options)?;
                    }
                    let Some(ctx) = context.borrow().clone() else {
                        return Err(mlua::Error::external(
                            "measure_text: there's no window to lay text out in yet",
                        ));
                    };
                    let family = match &measured.font {
                        Some(path) => fonts.borrow_mut().family(&ctx, path),
                        None => egui::FontFamily::Proportional,
                    };
                    let font = egui::FontId::new(measured.size, family);
                    let size = ctx.fonts_mut(|fonts| {
                        fonts
                            .layout_no_wrap(measured.text, font, egui::Color32::WHITE)
                            .size()
                    });
                    Ok((size.x, size.y))
                })?;
        globals.set("measure_text", measure_text)?;

        // emit_particles(scene_id, entity_id, count [, x, y]): a burst of
        // `count` particles (at most MAX_BURST) from an emitter, at its
        // position or at x, y. The particles live on if the emitter is
        // removed right after (an explosion where an enemy was).
        let manager = Rc::clone(scene_manager);
        let bursts = Rc::clone(&self.particle_bursts);
        let emit_particles = self.lua.create_function(
            move |_,
                  (scene_id, entity_id, count, x, y): (
                String,
                String,
                f64,
                Option<f32>,
                Option<f32>,
            )| {
                let scene_uuid = parse_uuid(&scene_id, "scene")?;
                let entity_uuid = parse_uuid(&entity_id, "entity")?;
                if count.is_nan() {
                    return Err(emit_particles_error("the count must be a number"));
                }
                let origin = match (x, y) {
                    (None, None) => None,
                    (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Some((x, y)),
                    _ => {
                        return Err(emit_particles_error(
                            "give both x and y, as finite numbers, or neither",
                        ));
                    }
                };
                let manager = manager.borrow();
                let scene = manager.get_scene(scene_uuid).ok_or_else(|| {
                    emit_particles_error(format!("scene '{}' not found", scene_uuid))
                })?;
                let entity = scene
                    .get_entity(entity_uuid)
                    .map_err(emit_particles_error)?;
                // Where the emitter is in the world (a child where its
                // parents take it)
                let world = scene.world_transform_of(entity);
                let origin = origin.unwrap_or((world.x, world.y));
                // (The float-to-int conversion saturates)
                let count = count.clamp(0.0, MAX_BURST as f64) as u32;
                let mut burst = ParticleBurst::from_entity(entity, count, Some(origin))
                    .ok_or_else(|| {
                        emit_particles_error(format!(
                            "entity '{}' isn't a particle emitter (it has no particle_rate)",
                            entity.name
                        ))
                    })?;
                burst.z = world.z;
                let mut bursts = bursts.borrow_mut();
                // A runaway loop can't queue more than the particles allowed
                if count > 0 && bursts.len() < MAX_PARTICLES {
                    bursts.push(burst);
                }
                Ok(())
            },
        )?;
        globals.set("emit_particles", emit_particles)?;

        // play_animation(scene_id, entity_id, frames [, {fps = 10, loop = true, restart = false}]):
        // play sprite sheet frames ("0-3", "0,1,2,1"), or a tag of the
        // entity's atlas ("run"). Starts over when the
        // frames differ from the current animation (or with restart = true),
        // so calling it every frame keeps the animation running. Creates the
        // animation attributes the entity doesn't have.
        let manager = Rc::clone(scene_manager);
        let play_animation = self.lua.create_function(
            move |_,
                  (scene_id, entity_id, frames, options): (
                String,
                String,
                String,
                Option<Table>,
            )| {
                let options = animation_options(options.as_ref())?;
                let parsed = parse_frames(&frames);
                let scene_uuid = parse_uuid(&scene_id, "scene")?;
                let entity_uuid = parse_uuid(&entity_id, "entity")?;

                let mut manager = manager.borrow_mut();
                let entity = manager
                    .get_scene_mut(scene_uuid)
                    .ok_or_else(|| {
                        play_animation_error(format!("scene '{}' not found", scene_uuid))
                    })?
                    .get_entity_mut(entity_uuid)
                    .map_err(play_animation_error)?;
                // Frame numbers, or a tag of the entity's atlas
                if let Err(problem) = parsed {
                    let tag = match crate::render::atlas::entity_atlas(entity) {
                        Some(Ok(atlas)) => atlas.tag(frames.trim()).is_some(),
                        _ => false,
                    };
                    if !tag {
                        return Err(play_animation_error(format!(
                            "{} (nor a tag of the entity's atlas)",
                            problem
                        )));
                    }
                }

                let restart =
                    options.restart || entity.get_string("animation") != Some(frames.as_str());
                let mut set = |name: &str, value: AttributeValue| {
                    entity
                        .set_or_create_attribute(name, value)
                        .map_err(play_animation_error)
                };
                set("animation", AttributeValue::String(frames))?;
                if let Some(fps) = options.fps {
                    set("animation_fps", AttributeValue::Float(fps))?;
                }
                if let Some(looping) = options.looping {
                    set("animation_loop", AttributeValue::Boolean(looping))?;
                }
                if restart {
                    set("animation_time", AttributeValue::Float(0.0))?;
                }
                Ok(())
            },
        )?;
        globals.set("play_animation", play_animation)?;

        Ok(())
    }
}

//! Keyframe clips for scripts: `play_clip` and `stop_clip` set the
//! attributes the clip player reads (see `animation`), and the clips'
//! events reach the scripts' `on_animation_event` hooks.

use std::cell::RefCell;
use std::rc::Rc;

use mlua::{IntoLuaMulti, Table, Value};
use uuid::Uuid;

use super::instances::InstanceKey;
use super::{LuaScripting, parse_uuid};
use crate::animation::{AnimationEvent, CLIP_ATTRIBUTE, CLIP_LOOP, CLIP_SPEED, CLIP_TIME};
use crate::logger::LOGGER;
use crate::scene::{AttributeValue, Entity, SceneManager};

fn clip_error(function: &str, message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::external(format!("{}: {}", function, message))
}

/// `play_clip`'s options.
#[derive(Default)]
struct ClipOptions {
    looping: Option<bool>,
    speed: Option<f32>,
    restart: bool,
}

fn clip_options(options: Option<&Table>) -> mlua::Result<ClipOptions> {
    const NAME: &str = "play_clip";
    let mut parsed = ClipOptions::default();
    let Some(options) = options else {
        return Ok(parsed);
    };
    for pair in options.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = key else {
            return Err(clip_error(NAME, "option names must be strings"));
        };
        match (key.to_str()?.as_ref(), value) {
            ("loop", Value::Boolean(looping)) => parsed.looping = Some(looping),
            ("restart", Value::Boolean(restart)) => parsed.restart = restart,
            ("speed", Value::Integer(speed)) => parsed.speed = Some(speed as f32),
            ("speed", Value::Number(speed)) => parsed.speed = Some(speed as f32),
            (name @ ("loop" | "restart" | "speed"), other) => {
                return Err(clip_error(
                    NAME,
                    format!("{} has the wrong type ({})", name, other.type_name()),
                ));
            }
            (unknown, _) => {
                return Err(clip_error(
                    NAME,
                    format!(
                        "unknown option '{}' (expected loop, speed or restart)",
                        unknown
                    ),
                ));
            }
        }
    }
    if parsed
        .speed
        .is_some_and(|speed| !speed.is_finite() || speed < 0.0)
    {
        return Err(clip_error(NAME, "speed must be a number at least 0"));
    }
    Ok(parsed)
}

/// An entity of a scene, for a binding.
fn entity_of<'a>(
    manager: &'a mut SceneManager,
    function: &str,
    scene_id: &str,
    entity_id: &str,
) -> mlua::Result<&'a mut Entity> {
    let scene_id = parse_uuid(scene_id, "scene")?;
    let entity_id = parse_uuid(entity_id, "entity")?;
    manager
        .get_scene_mut(scene_id)
        .ok_or_else(|| clip_error(function, format!("scene '{}' not found", scene_id)))?
        .get_entity_mut(entity_id)
        .map_err(|error| clip_error(function, error))
}

impl LuaScripting {
    pub(crate) fn register_clip_bindings(
        &mut self,
        scene_manager: &Rc<RefCell<SceneManager>>,
    ) -> Result<(), mlua::Error> {
        let globals = self.lua.globals();

        // play_clip(scene_id, entity_id, path [, {loop, speed, restart}]):
        // play a clip file (see animation). Starts over when it isn't the
        // clip playing (or with restart = true), so calling it every frame
        // keeps it running. Sets the entity's clip attributes.
        let manager = Rc::clone(scene_manager);
        let play_clip =
            self.lua.create_function(
                move |_,
                      (scene_id, entity_id, path, options): (
                    String,
                    String,
                    String,
                    Option<Table>,
                )| {
                    const NAME: &str = "play_clip";
                    let options = clip_options(options.as_ref())?;
                    if path.trim().is_empty() {
                        return Err(clip_error(NAME, "the clip's path is empty"));
                    }
                    let mut manager = manager.borrow_mut();
                    let entity = entity_of(&mut manager, NAME, &scene_id, &entity_id)?;
                    let restart =
                        options.restart || entity.get_string(CLIP_ATTRIBUTE) != Some(&path);
                    let mut set = |name: &str, value: AttributeValue| {
                        entity
                            .set_or_create_attribute(name, value)
                            .map_err(|error| clip_error(NAME, error))
                    };
                    set(CLIP_ATTRIBUTE, AttributeValue::String(path))?;
                    if let Some(speed) = options.speed {
                        set(CLIP_SPEED, AttributeValue::Float(speed))?;
                    }
                    if let Some(looping) = options.looping {
                        set(CLIP_LOOP, AttributeValue::Boolean(looping))?;
                    }
                    if restart {
                        set(CLIP_TIME, AttributeValue::Float(0.0))?;
                    }
                    Ok(())
                },
            )?;
        globals.set("play_clip", play_clip)?;

        // stop_clip(scene_id, entity_id): no clip plays on the entity; it
        // stays as the clip left it.
        let manager = Rc::clone(scene_manager);
        let stop_clip =
            self.lua
                .create_function(move |_, (scene_id, entity_id): (String, String)| {
                    const NAME: &str = "stop_clip";
                    let mut manager = manager.borrow_mut();
                    let entity = entity_of(&mut manager, NAME, &scene_id, &entity_id)?;
                    if entity.get_string(CLIP_ATTRIBUTE).is_some() {
                        entity
                            .set_or_create_attribute(
                                CLIP_ATTRIBUTE,
                                AttributeValue::String(String::new()),
                            )
                            .map_err(|error| clip_error(NAME, error))?;
                    }
                    Ok(())
                })?;
        globals.set("stop_clip", stop_clip)?;
        Ok(())
    }

    /// Call `on_animation_event(scene_id, entity_id, event, clip)` in each
    /// script of the entities whose clips reached events this frame, in
    /// order (see `animation::advance_clips`); errors are logged.
    pub fn dispatch_animation_events(&mut self, scene_id: Uuid, events: &[AnimationEvent]) {
        let Some(manager) = self.scene_manager.clone() else {
            return;
        };
        for event in events {
            let scripts = manager
                .borrow()
                .get_scene(scene_id)
                .and_then(|scene| scene.get_entity(event.entity).ok())
                .map(|entity| entity.scripts.clone());
            let Some(scripts) = scripts else {
                continue;
            };
            let args = self.lua_id(scene_id).and_then(|scene| {
                let entity = self.lua_id(event.entity)?;
                (scene, entity, event.name.as_str(), event.clip.as_str()).into_lua_multi(&self.lua)
            });
            let args = match args {
                Ok(args) => args,
                Err(error) => {
                    LOGGER.error(format!("on_animation_event: {}", error));
                    continue;
                }
            };
            for path in &scripts {
                let script = self.runner.ensure_loaded(&self.lua, path);
                let key = InstanceKey {
                    entity: event.entity,
                    script,
                };
                let result = self.runner.call_function(
                    &self.lua,
                    key,
                    scene_id,
                    "on_animation_event",
                    args.clone(),
                );
                if let Err(error) = result {
                    LOGGER.error(format!(
                        "Script on_animation_event error for entity {} ({}): {}",
                        event.entity,
                        path.display(),
                        error
                    ));
                }
            }
        }
    }
}

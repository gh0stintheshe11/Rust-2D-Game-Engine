//! Entities shown, set aside and found: `set_visible`, `set_active`, tags
//! and `find_entities`.

use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Table, Value};

use super::{LuaScripting, parse_uuid, playing_entity};
use crate::physics::PhysicsEngine;
use crate::scene::SceneManager;

fn error(function: &str, message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::external(format!("{}: {}", function, message))
}

/// What `find_entities` looks for.
#[derive(Default)]
struct Search {
    tag: Option<String>,
    name: Option<String>,
    inactive: bool,
}

/// Read `find_entities`' options. Runs before the scene is borrowed:
/// reading a table can run Lua code.
fn search(options: Option<Table>) -> mlua::Result<Search> {
    const F: &str = "find_entities";
    let mut search = Search::default();
    let Some(options) = options else {
        return Ok(search);
    };
    for pair in options.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = key else {
            return Err(error(F, "option names must be strings"));
        };
        match (key.to_str()?.as_ref(), value) {
            ("tag", Value::String(tag)) => search.tag = Some(tag.to_str()?.to_string()),
            ("name", Value::String(name)) => search.name = Some(name.to_str()?.to_string()),
            ("inactive", Value::Boolean(inactive)) => search.inactive = inactive,
            (key, _) => {
                return Err(error(
                    F,
                    format!(
                        "unknown or invalid option '{}' (expected tag, name, inactive)",
                        key
                    ),
                ));
            }
        }
    }
    Ok(search)
}

impl LuaScripting {
    pub(crate) fn register_entity_bindings(
        &mut self,
        scene_manager: &Rc<RefCell<SceneManager>>,
        physics_engine: &Rc<RefCell<PhysicsEngine>>,
    ) -> Result<(), mlua::Error> {
        let globals = self.lua.globals();

        // set_visible(entity_id, visible): show or hide an entity of the
        // playing scene; a hidden one still plays (scripts, collisions)
        let manager = Rc::clone(scene_manager);
        let set_visible =
            self.lua
                .create_function(move |_, (entity_id, visible): (String, bool)| {
                    let mut manager = manager.borrow_mut();
                    let (_, entity) = playing_entity(&mut manager, "set_visible", &entity_id)?;
                    entity.visible = visible;
                    Ok(())
                })?;
        globals.set("set_visible", set_visible)?;

        // is_visible(entity_id) -> whether it's drawn: visible and active
        let manager = Rc::clone(scene_manager);
        let is_visible = self.lua.create_function(move |_, entity_id: String| {
            let mut manager = manager.borrow_mut();
            let (_, entity) = playing_entity(&mut manager, "is_visible", &entity_id)?;
            Ok(entity.visible && entity.active)
        })?;
        globals.set("is_visible", is_visible)?;

        // set_active(entity_id, active): set an entity of the playing scene
        // aside, or bring it back: inactive, it isn't drawn, its body
        // doesn't collide and its scripts' hooks don't run
        let manager = Rc::clone(scene_manager);
        let physics = Rc::clone(physics_engine);
        let set_active =
            self.lua
                .create_function(move |_, (entity_id, active): (String, bool)| {
                    let mut manager = manager.borrow_mut();
                    let (_, entity) = playing_entity(&mut manager, "set_active", &entity_id)?;
                    entity.active = active;
                    physics.borrow_mut().set_enabled(entity.id, active);
                    Ok(())
                })?;
        globals.set("set_active", set_active)?;

        // is_active(entity_id) -> whether it takes part in the game
        let manager = Rc::clone(scene_manager);
        let is_active = self.lua.create_function(move |_, entity_id: String| {
            let mut manager = manager.borrow_mut();
            let (_, entity) = playing_entity(&mut manager, "is_active", &entity_id)?;
            Ok(entity.active)
        })?;
        globals.set("is_active", is_active)?;

        // add_tag(entity_id, tag) -> whether it wasn't tagged so already
        let manager = Rc::clone(scene_manager);
        let add_tag = self
            .lua
            .create_function(move |_, (entity_id, tag): (String, String)| {
                let mut manager = manager.borrow_mut();
                let (_, entity) = playing_entity(&mut manager, "add_tag", &entity_id)?;
                entity.add_tag(&tag).map_err(|e| error("add_tag", e))
            })?;
        globals.set("add_tag", add_tag)?;

        // remove_tag(entity_id, tag) -> whether it had the tag
        let manager = Rc::clone(scene_manager);
        let remove_tag =
            self.lua
                .create_function(move |_, (entity_id, tag): (String, String)| {
                    let mut manager = manager.borrow_mut();
                    let (_, entity) = playing_entity(&mut manager, "remove_tag", &entity_id)?;
                    Ok(entity.remove_tag(&tag))
                })?;
        globals.set("remove_tag", remove_tag)?;

        // has_tag(entity_id, tag) -> bool
        let manager = Rc::clone(scene_manager);
        let has_tag = self
            .lua
            .create_function(move |_, (entity_id, tag): (String, String)| {
                let mut manager = manager.borrow_mut();
                let (_, entity) = playing_entity(&mut manager, "has_tag", &entity_id)?;
                Ok(entity.has_tag(&tag))
            })?;
        globals.set("has_tag", has_tag)?;

        // get_tags(entity_id) -> {tag, ...}
        let manager = Rc::clone(scene_manager);
        let get_tags = self.lua.create_function(move |_, entity_id: String| {
            let mut manager = manager.borrow_mut();
            let (_, entity) = playing_entity(&mut manager, "get_tags", &entity_id)?;
            Ok(entity.tags.clone())
        })?;
        globals.set("get_tags", get_tags)?;

        // find_entities(scene_id [, {tag = "enemy", name = "bat", inactive =
        // true}]) -> ids of the scene's entities with that tag and name (both
        // optional), in the scene's order; active ones only, unless inactive
        let manager = Rc::clone(scene_manager);
        let find_entities =
            self.lua
                .create_function(move |_, (scene_id, options): (String, Option<Table>)| {
                    let search = search(options)?;
                    let scene_uuid = parse_uuid(&scene_id, "scene")?;
                    let manager = manager.borrow();
                    let scene = manager.get_scene(scene_uuid).ok_or_else(|| {
                        error("find_entities", format!("scene {} not found", scene_uuid))
                    })?;
                    let found: Vec<String> = scene
                        .entities
                        .values()
                        .filter(|entity| search.inactive || scene.is_active(entity))
                        .filter(|entity| search.tag.as_ref().is_none_or(|tag| entity.has_tag(tag)))
                        .filter(|entity| {
                            search.name.as_ref().is_none_or(|name| &entity.name == name)
                        })
                        .map(|entity| entity.id.to_string())
                        .collect();
                    Ok(found)
                })?;
        globals.set("find_entities", find_entities)?;

        Ok(())
    }
}

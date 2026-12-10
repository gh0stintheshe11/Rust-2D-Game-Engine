//! Scripts calling scripts, and entities' scripts: `send`, `set_script`,
//! `add_script` and `remove_script`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use mlua::MultiValue;
use uuid::Uuid;

use super::global_scripts::global_script_named;
use super::instances::{InstanceKey, Runner};
use super::{LuaScripting, playing_entity};
use crate::project::ProjectManager;
use crate::scene::SceneManager;

fn error(function: &str, message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::external(format!("{}: {}", function, message))
}

/// Forget the instances of the scripts an entity no longer runs: their
/// `self`, and with it their timers and tweens.
fn forget_detached(runner: &Runner, entity: Uuid, before: &[PathBuf], after: &[PathBuf]) {
    for path in before.iter().filter(|path| !after.contains(path)) {
        runner.forget_instance(InstanceKey {
            entity,
            script: runner.id(path),
        });
    }
}

impl LuaScripting {
    pub(crate) fn register_script_bindings(
        &mut self,
        scene_manager: &Rc<RefCell<SceneManager>>,
    ) -> Result<(), mlua::Error> {
        let globals = self.lua.globals();

        // send(entity_id, name, ...) -> what the function returned: call the
        // function `name` of an entity of the playing scene, in each of its
        // scripts that has one, as that script's instance (its `self`), with
        // the arguments; returns the first one's results. An entity spawned
        // this frame runs its `init` first. Nothing happens when no script
        // has such a function; an entity that isn't there is an error.
        // Instead of an entity's id, a global script's name (its file's,
        // without .lua) calls that global script's function
        let manager = Rc::clone(scene_manager);
        let runner = self.runner.clone();
        let global_scripts = Rc::clone(&self.global_scripts);
        let send = self.lua.create_function(
            move |lua, (entity_id, name, args): (String, String, MultiValue)| {
                if Uuid::parse_str(&entity_id).is_err() {
                    let global = global_script_named(&global_scripts.borrow(), &entity_id);
                    let Some(path) = global else {
                        return Err(error(
                            "send",
                            format!("no entity or global script \"{}\"", entity_id),
                        ));
                    };
                    let scene_id = manager
                        .borrow()
                        .active_scene
                        .ok_or_else(|| error("send", "no scene plays"))?;
                    let key = InstanceKey::global(runner.ensure_loaded(lua, &path));
                    let results = runner.call_function(lua, key, scene_id, &name, args)?;
                    return Ok(results.unwrap_or_default());
                }
                let (scene_id, entity, scripts) = {
                    let mut manager = manager.borrow_mut();
                    let (scene_id, entity) = playing_entity(&mut manager, "send", &entity_id)?;
                    (scene_id, entity.id, entity.scripts.clone())
                };
                let mut results = None;
                for path in &scripts {
                    // A script no entity ran yet (a template's) loads now
                    let script = runner.ensure_loaded(lua, path);
                    let key = InstanceKey { entity, script };
                    results = runner.call_function(lua, key, scene_id, &name, args.clone())?;
                    if results.is_some() {
                        break;
                    }
                }
                Ok(results.unwrap_or_default())
            },
        )?;
        globals.set("send", send)?;

        // set_script(entity_id, path): make `path` the only script of an
        // entity of the playing scene; it starts running next frame (its
        // `init` first). Scripts it replaces stop, with their timers.
        let manager = Rc::clone(scene_manager);
        let runner = self.runner.clone();
        let set_script =
            self.lua
                .create_function(move |_, (entity_id, path): (String, String)| {
                    let mut manager = manager.borrow_mut();
                    let (_, entity) = playing_entity(&mut manager, "set_script", &entity_id)?;
                    let before = entity.scripts.clone();
                    entity
                        .set_script(ProjectManager::resolve_asset_path(&path))
                        .map_err(|e| error("set_script", e))?;
                    forget_detached(&runner, entity.id, &before, &entity.scripts);
                    Ok(())
                })?;
        globals.set("set_script", set_script)?;

        // add_script(entity_id, path): run `path` for an entity of the
        // playing scene too, after its other scripts, from next frame on (its
        // `init` first). A script it runs already is an error.
        let manager = Rc::clone(scene_manager);
        let add_script =
            self.lua
                .create_function(move |_, (entity_id, path): (String, String)| {
                    let mut manager = manager.borrow_mut();
                    let (_, entity) = playing_entity(&mut manager, "add_script", &entity_id)?;
                    entity
                        .add_script(ProjectManager::resolve_asset_path(&path))
                        .map_err(|e| error("add_script", e))
                })?;
        globals.set("add_script", add_script)?;

        // remove_script(entity_id, path) -> whether the entity ran it: stop
        // running a script for an entity of the playing scene, with the
        // timers and tweens its instance made
        let manager = Rc::clone(scene_manager);
        let runner = self.runner.clone();
        let remove_script =
            self.lua
                .create_function(move |_, (entity_id, path): (String, String)| {
                    let mut manager = manager.borrow_mut();
                    let (_, entity) = playing_entity(&mut manager, "remove_script", &entity_id)?;
                    let before = entity.scripts.clone();
                    let removed = entity
                        .remove_script(&ProjectManager::resolve_asset_path(&path))
                        .is_ok();
                    forget_detached(&runner, entity.id, &before, &entity.scripts);
                    Ok(removed)
                })?;
        globals.set("remove_script", remove_script)?;

        Ok(())
    }
}

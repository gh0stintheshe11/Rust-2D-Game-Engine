//! Global scripts: the project's scripts that run for the whole game, in
//! every scene, rather than for an entity (Project > Global Scripts…). Each
//! file runs as one instance, with its own `self`, from Play to Stop:
//!
//! - `init(scene_id)`: once, before the first scene's scripts start;
//! - `on_scene_start(scene_id)`: when a scene starts (the first one too,
//!   and one started again), before its scripts start;
//! - `update(scene_id)`: every frame, after the scene's scripts, so what it
//!   draws is on top of what they draw (a HUD, a pause menu);
//! - `fixed_update(scene_id)`: before every physics step, after the scene's.
//!
//! Other scripts call their functions with `send(name, function, ...)`,
//! `name` being the file's name without `.lua`. Their timers go on across
//! scene changes.

use std::path::PathBuf;

use mlua::Function as LuaFunction;
use uuid::Uuid;

use super::LuaScripting;
use super::instances::{CompiledScript, InstanceKey};
use crate::logger::LOGGER;

/// The global script among `paths` that `send` reaches by `name`: the first
/// whose file is named so, without its `.lua`.
pub(super) fn global_script_named(paths: &[PathBuf], name: &str) -> Option<PathBuf> {
    paths
        .iter()
        .find(|path| path.file_stem().is_some_and(|stem| stem == name))
        .cloned()
}

impl LuaScripting {
    /// Run these script files for the whole game, in every scene (see the
    /// module docs), from the next session on. Their order is the order
    /// their hooks run in.
    pub fn set_global_scripts(&mut self, paths: Vec<PathBuf>) {
        *self.global_scripts.borrow_mut() = paths;
    }

    /// The global scripts' files (see
    /// [`set_global_scripts`](Self::set_global_scripts)).
    pub fn global_scripts(&self) -> Vec<PathBuf> {
        self.global_scripts.borrow().clone()
    }

    /// The global scripts as they run (loaded, or loaded again when their
    /// file changed), with their instances.
    fn loaded_global_scripts(&mut self) -> Vec<(InstanceKey, CompiledScript, PathBuf)> {
        let paths = self.global_scripts.borrow().clone();
        paths
            .into_iter()
            .filter_map(|path| {
                let id = self.runner.refresh(&self.lua, &path);
                let script = self.runner.script(id)?;
                Some((InstanceKey::global(id), script, path))
            })
            .collect()
    }

    /// Before the scene's scripts, every frame: the global scripts' `init`
    /// (once a session, or again after it failed and the file changed),
    /// then, when a scene started, their `on_scene_start`.
    pub(super) fn start_global_scripts(&mut self, scene_id: Uuid) -> Result<(), String> {
        if self.global_scripts.borrow().is_empty() {
            return Ok(());
        }
        let mut ready = Vec::new();
        for (key, script, path) in self.loaded_global_scripts() {
            if self
                .runner
                .ensure_initialized(&self.lua, key, scene_id, &script)
            {
                ready.push((key, script, path));
            }
        }
        if std::mem::take(&mut self.global_scene_started) {
            let hooks = ready
                .into_iter()
                .filter_map(|(key, script, path)| {
                    let hook = script.on_scene_start_fn.clone()?;
                    Some((key, script, hook, path))
                })
                .collect();
            self.run_global_hooks(scene_id, "on_scene_start", hooks)?;
        }
        Ok(())
    }

    /// After the scene's scripts, every frame: the global scripts' `update`.
    pub(super) fn update_global_scripts(&mut self, scene_id: Uuid) -> Result<(), String> {
        let hooks = self.global_hooks(scene_id, |script| script.update_fn.clone());
        self.run_global_hooks(scene_id, "update", hooks)
    }

    /// Before a physics step, after the scene's scripts: the global
    /// scripts' `fixed_update`.
    pub(super) fn fixed_update_global_scripts(&mut self, scene_id: Uuid) -> Result<(), String> {
        let hooks = self.global_hooks(scene_id, |script| script.fixed_update_fn.clone());
        self.run_global_hooks(scene_id, "fixed_update", hooks)
    }

    /// One of the hooks of the global scripts whose `init` ran, in their
    /// order.
    fn global_hooks(
        &mut self,
        scene_id: Uuid,
        hook: impl Fn(&CompiledScript) -> Option<LuaFunction>,
    ) -> Vec<(InstanceKey, CompiledScript, LuaFunction, PathBuf)> {
        let paths = self.global_scripts.borrow().clone();
        paths
            .into_iter()
            .filter_map(|path| {
                let key = InstanceKey::global(self.runner.id(&path));
                let script = self.runner.script(key.script)?;
                let function = hook(&script)?;
                self.runner
                    .ensure_initialized(&self.lua, key, scene_id, &script)
                    .then_some((key, script, function, path))
            })
            .collect()
    }

    /// Call each hook with the scene's id, as its global script's instance;
    /// a failing one is reported, and the others run.
    fn run_global_hooks(
        &mut self,
        scene_id: Uuid,
        name: &str,
        hooks: Vec<(InstanceKey, CompiledScript, LuaFunction, PathBuf)>,
    ) -> Result<(), String> {
        if hooks.is_empty() {
            return Ok(());
        }
        let scene_arg = self.lua_id(scene_id).map_err(|e| e.to_string())?;
        for (key, script, hook, path) in hooks {
            let result = self
                .runner
                .hook_in(&self.lua, key, &script, &hook, &scene_arg);
            if let Err(e) = result {
                LOGGER.error(format!(
                    "Global script {}() error ({}): {}",
                    name,
                    path.display(),
                    e
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_global_scripts_are_named_by_their_files() {
        let paths = [
            PathBuf::from("/game/assets/scripts/game.lua"),
            PathBuf::from("/game/assets/scripts/ui/hud.lua"),
            PathBuf::from("/game/assets/scripts/other/game.lua"),
        ];
        assert_eq!(global_script_named(&paths, "game"), Some(paths[0].clone()));
        assert_eq!(global_script_named(&paths, "hud"), Some(paths[1].clone()));
        assert_eq!(global_script_named(&paths, "game.lua"), None);
        assert_eq!(global_script_named(&paths, "music"), None);
    }
}

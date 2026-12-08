//! Script files and their instances.
//!
//! An entity runs each of its script files as an instance of its own: the
//! file's code and top-level variables are shared by every entity using it,
//! but each instance has its own `self` table and runs its own `init`.
//! [`Runner`] keeps the files and instances and makes every call into
//! scripts. The scripting engine and the bindings that call scripts (`send`,
//! `remove_entity`'s `on_destroy`, timers) share one, so none of its
//! `RefCell`s is borrowed while Lua runs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::{BuildHasherDefault, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Instant, SystemTime};

use mlua::{Function as LuaFunction, Lua, MultiValue, Table, Value};
use uuid::Uuid;

use super::SCRIPT_TIME_LIMIT;
use crate::logger::LOGGER;

/// A script file of the session, by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScriptId(usize);

/// One entity's instance of one script file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct InstanceKey {
    pub entity: Uuid,
    pub script: ScriptId,
}

/// A compiled script file: its environment (holding the file's top-level
/// variables and functions) and lifecycle hooks.
#[derive(Clone)]
pub(crate) struct CompiledScript {
    modified: Option<SystemTime>,
    pub env: Table,
    /// The file mentions `self`, so its instances get one. Files that don't
    /// cost nothing more per call.
    uses_self: bool,
    pub init_fn: Option<LuaFunction>,
    pub update_fn: Option<LuaFunction>,
    pub fixed_update_fn: Option<LuaFunction>,
    pub on_collision_fn: Option<LuaFunction>,
    pub on_collision_end_fn: Option<LuaFunction>,
    pub on_destroy_fn: Option<LuaFunction>,
}

/// What is known about one script file this session.
enum ScriptSlot {
    Ready(CompiledScript),
    /// The file at `modified` doesn't compile or run; the last version that
    /// did (if any) keeps running until the file is fixed.
    Broken {
        modified: Option<SystemTime>,
        last_good: Option<CompiledScript>,
    },
}

impl ScriptSlot {
    fn usable(&self) -> Option<&CompiledScript> {
        match self {
            ScriptSlot::Ready(script) => Some(script),
            ScriptSlot::Broken { last_good, .. } => last_good.as_ref(),
        }
    }

    fn modified(&self) -> Option<SystemTime> {
        match self {
            ScriptSlot::Ready(script) => script.modified,
            ScriptSlot::Broken { modified, .. } => *modified,
        }
    }
}

/// Where an instance is with its `init`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Init {
    /// Running: calls into the instance from its own `init` go ahead
    Running,
    Done,
    /// `init` raised an error: the instance's other hooks are skipped until
    /// its file changes
    Failed,
}

/// Hashes instance keys quickly (FxHash's mixing): every instance is looked
/// up every frame, and entity ids are random already, so SipHash's defense
/// against chosen keys buys nothing.
#[derive(Default)]
struct KeyHasher(u64);

impl KeyHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl Hasher for KeyHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

struct Instance {
    init: Init,
    /// `self`, made when first needed, for files that use it
    self_table: Option<Table>,
}

#[derive(Default)]
struct Host {
    ids: HashMap<PathBuf, ScriptId>,
    paths: Vec<PathBuf>,
    /// By script id; `None` until the file is first loaded
    slots: Vec<Option<ScriptSlot>>,
    /// By script id: the instance `self` set in the file's environment now,
    /// while one of its instances runs
    bound: Vec<Option<Table>>,
    instances: HashMap<InstanceKey, Instance, BuildHasherDefault<KeyHasher>>,
    /// The scene the instances belong to (`self.scene_id`)
    scene: Option<Uuid>,
}

/// What a call into an instance changed in its file's environment.
struct Binding {
    env: Table,
    table: Table,
    previous: Option<Table>,
}

/// Keeps the session's script files and their instances, and makes the
/// calls into them.
#[derive(Clone)]
pub(crate) struct Runner {
    host: Rc<RefCell<Host>>,
    /// The instance whose code runs: what it makes (timers, tweens) is its
    /// own
    current: Rc<Cell<Option<InstanceKey>>>,
    /// When the running call must be aborted (see [`SCRIPT_TIME_LIMIT`])
    deadline: Rc<Cell<Option<Instant>>>,
}

impl Runner {
    pub(crate) fn new(deadline: Rc<Cell<Option<Instant>>>) -> Self {
        Self {
            host: Rc::default(),
            current: Rc::default(),
            deadline,
        }
    }

    /// Forget every file and instance: a new session, in a new VM.
    pub(crate) fn reset(&self) {
        *self.host.borrow_mut() = Host::default();
        self.current.set(None);
    }

    /// Start over in a new scene: every instance is new there (the files
    /// stay loaded).
    pub(crate) fn begin_scene(&self) {
        self.host.borrow_mut().instances.clear();
    }

    /// The scene the instances run in (for `self.scene_id`).
    pub(crate) fn set_scene(&self, scene: Uuid) {
        self.host.borrow_mut().scene = Some(scene);
    }

    /// Forget the instances of entities that are gone.
    pub(crate) fn retain_entities(&self, mut exists: impl FnMut(Uuid) -> bool) {
        self.host
            .borrow_mut()
            .instances
            .retain(|key, _| exists(key.entity));
    }

    /// Forget an entity's instance of a script (it was detached).
    pub(crate) fn forget_instance(&self, key: InstanceKey) {
        self.host.borrow_mut().instances.remove(&key);
    }

    pub(crate) fn has_instance(&self, key: InstanceKey) -> bool {
        self.host.borrow().instances.contains_key(&key)
    }

    /// The instance whose code runs, if any.
    pub(crate) fn current(&self) -> Option<InstanceKey> {
        self.current.get()
    }

    /// The number of a script file.
    pub(crate) fn id(&self, path: &Path) -> ScriptId {
        let mut host = self.host.borrow_mut();
        if let Some(id) = host.ids.get(path) {
            return *id;
        }
        let id = ScriptId(host.paths.len());
        host.paths.push(path.to_path_buf());
        host.slots.push(None);
        host.bound.push(None);
        host.ids.insert(path.to_path_buf(), id);
        id
    }

    pub(crate) fn path(&self, id: ScriptId) -> PathBuf {
        self.host.borrow().paths[id.0].clone()
    }

    /// Whether any loaded script file `has` something (a hook, say).
    pub(crate) fn any_script(&self, has: impl Fn(&CompiledScript) -> bool) -> bool {
        self.host
            .borrow()
            .slots
            .iter()
            .flatten()
            .filter_map(ScriptSlot::usable)
            .any(has)
    }

    /// The version of a script file that runs, if any.
    pub(crate) fn script(&self, id: ScriptId) -> Option<CompiledScript> {
        let host = self.host.borrow();
        host.slots.get(id.0)?.as_ref()?.usable().cloned()
    }

    /// Load a script file if it's new or changed on disk since it was last
    /// loaded. Errors are logged once per change of the file; a file that
    /// breaks keeps running its last good version.
    pub(crate) fn refresh(&self, lua: &Lua, path: &Path) -> ScriptId {
        let id = self.id(path);
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let unchanged = matches!(
            &self.host.borrow().slots[id.0],
            Some(slot) if slot.modified() == modified
        );
        if !unchanged {
            self.load(lua, id, path, modified);
        }
        id
    }

    /// Load a script file unless it was loaded already (without checking it
    /// for changes, which [`refresh`](Self::refresh) does every frame).
    pub(crate) fn ensure_loaded(&self, lua: &Lua, path: &Path) -> ScriptId {
        let id = self.id(path);
        if self.host.borrow().slots[id.0].is_none() {
            let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
            self.load(lua, id, path, modified);
        }
        id
    }

    fn load(&self, lua: &Lua, id: ScriptId, path: &Path, modified: Option<SystemTime>) {
        let previous = self.script(id);
        // No borrow is held while the file's top-level code runs: it may
        // call bindings
        let slot = match self.compile(lua, path, modified, previous.as_ref()) {
            Ok(script) => {
                if previous.is_some() {
                    LOGGER.info(format!("Reloaded script {}", path.display()));
                }
                ScriptSlot::Ready(script)
            }
            Err(e) => {
                let fallback = if previous.is_some() {
                    " The previous version keeps running."
                } else {
                    ""
                };
                LOGGER.error(format!("{}{}", e, fallback));
                ScriptSlot::Broken {
                    modified,
                    last_good: previous,
                }
            }
        };
        let mut host = self.host.borrow_mut();
        if matches!(slot, ScriptSlot::Ready(_)) {
            // Instances whose init failed get another chance
            host.instances
                .retain(|key, instance| key.script != id || instance.init != Init::Failed);
        }
        host.slots[id.0] = Some(slot);
        host.bound[id.0] = None;
    }

    /// Read and run a script file in a fresh environment. On a reload, the
    /// previous version's variables (but not its functions, nor `self`) are
    /// carried over first, so state set up in `init` survives; the file's
    /// top-level code may still overwrite it.
    fn compile(
        &self,
        lua: &Lua,
        path: &Path,
        modified: Option<SystemTime>,
        previous: Option<&CompiledScript>,
    ) -> Result<CompiledScript, String> {
        let source = std::fs::read_to_string(path)
            .map_err(|e| format!("Can't read script {}: {}", path.display(), e))?;
        let env = new_environment(lua, previous)
            .map_err(|e| format!("Error creating script env: {}", e))?;
        self.limited(|| {
            lua.load(&source)
                .set_name(path.display().to_string())
                .set_mode(mlua::chunk::ChunkMode::Text)
                .set_environment(env.clone())
                .exec()
        })
        .map_err(|e| format!("Error in script {}: {}", path.display(), e))?;
        let hook = |name: &str| env.raw_get::<Option<LuaFunction>>(name).ok().flatten();
        Ok(CompiledScript {
            modified,
            uses_self: source.contains("self"),
            init_fn: hook("init"),
            update_fn: hook("update"),
            fixed_update_fn: hook("fixed_update"),
            on_collision_fn: hook("on_collision"),
            on_collision_end_fn: hook("on_collision_end"),
            on_destroy_fn: hook("on_destroy"),
            env,
        })
    }

    /// Run a call into Lua under [`SCRIPT_TIME_LIMIT`], unless a call is
    /// under way already: the inner one shares its time.
    pub(crate) fn limited<R>(&self, call: impl FnOnce() -> mlua::Result<R>) -> mlua::Result<R> {
        if self.deadline.get().is_some() {
            return call();
        }
        self.deadline.set(Some(Instant::now() + SCRIPT_TIME_LIMIT));
        let result = call();
        self.deadline.set(None);
        result
    }

    /// Run `call` as the instance `key`: what it makes is its own, and in
    /// its file, `self` is the instance's table meanwhile.
    pub(crate) fn call_as<R>(
        &self,
        lua: &Lua,
        key: InstanceKey,
        call: impl FnOnce() -> mlua::Result<R>,
    ) -> mlua::Result<R> {
        let env = {
            let host = self.host.borrow();
            let script = host.slots.get(key.script.0).and_then(Option::as_ref);
            script
                .and_then(ScriptSlot::usable)
                .filter(|script| script.uses_self)
                .map(|script| script.env.clone())
        };
        self.call_with(lua, key, env, call)
    }

    /// [`call_as`](Self::call_as), for a call into `script`, the instance's
    /// file as loaded: what every frame's hooks use, as it needs no lookup
    /// for files without `self`.
    pub(crate) fn call_in<R>(
        &self,
        lua: &Lua,
        key: InstanceKey,
        script: &CompiledScript,
        call: impl FnOnce() -> mlua::Result<R>,
    ) -> mlua::Result<R> {
        let env = script.uses_self.then(|| script.env.clone());
        self.call_with(lua, key, env, call)
    }

    /// Run `call` as the instance, with its `self` set in `env` (the file's
    /// environment, given when the file uses `self`).
    fn call_with<R>(
        &self,
        lua: &Lua,
        key: InstanceKey,
        env: Option<Table>,
        call: impl FnOnce() -> mlua::Result<R>,
    ) -> mlua::Result<R> {
        let binding = match env {
            Some(env) => self.bind_self(lua, key, env)?,
            None => None,
        };
        let previous = self.current.replace(Some(key));
        let result = self.limited(call);
        self.current.set(previous);
        let unbound = match binding {
            Some(binding) => self.unbind_self(key, binding),
            None => Ok(()),
        };
        result.and_then(|value| unbound.map(|()| value))
    }

    /// Make an instance's `self` the `self` of its file's environment.
    fn bind_self(&self, lua: &Lua, key: InstanceKey, env: Table) -> mlua::Result<Option<Binding>> {
        let (table, scene) = {
            let host = self.host.borrow();
            let Some(instance) = host.instances.get(&key) else {
                return Ok(None);
            };
            (instance.self_table.clone(), host.scene)
        };
        let table = match table {
            Some(table) => table,
            None => {
                // Made with no borrow held: allocating can run finalizers
                let table = lua.create_table()?;
                table.raw_set("entity_id", key.entity.to_string())?;
                if let Some(scene) = scene {
                    table.raw_set("scene_id", scene.to_string())?;
                }
                let mut host = self.host.borrow_mut();
                let Some(instance) = host.instances.get_mut(&key) else {
                    return Ok(None);
                };
                instance.self_table.get_or_insert(table).clone()
            }
        };
        let previous = self.host.borrow_mut().bound[key.script.0].replace(table.clone());
        env.raw_set("self", &table)?;
        Ok(Some(Binding {
            env,
            table,
            previous,
        }))
    }

    /// Put back the `self` an instance's call replaced: the calling
    /// instance's, or `false` outside instances. (Never nil: a key set to
    /// nil and back every call makes Lua rebuild the table again and again
    /// as its garbage collector clears the key.) A script that assigned
    /// `self` a new table keeps it.
    fn unbind_self(&self, key: InstanceKey, binding: Binding) -> mlua::Result<()> {
        let Binding {
            env,
            table,
            previous,
        } = binding;
        if let Value::Table(now) = env.raw_get::<Value>("self")?
            && now != table
            && let Some(instance) = self.host.borrow_mut().instances.get_mut(&key)
        {
            instance.self_table = Some(now);
        }
        match &previous {
            Some(table) => env.raw_set("self", table)?,
            None => env.raw_set("self", false)?,
        }
        self.host.borrow_mut().bound[key.script.0] = previous;
        Ok(())
    }

    /// Run the instance's `init(scene_id, entity_id)` unless it ran (or is
    /// running); the instance starts to exist then. Returns whether its
    /// other hooks may run: not after its `init` failed.
    pub(crate) fn ensure_initialized(
        &self,
        lua: &Lua,
        key: InstanceKey,
        scene: Uuid,
        script: &CompiledScript,
    ) -> bool {
        match self.host.borrow_mut().instances.entry(key) {
            Entry::Occupied(instance) => return instance.get().init != Init::Failed,
            Entry::Vacant(entry) => {
                entry.insert(Instance {
                    init: Init::Running,
                    self_table: None,
                });
            }
        }
        let result = match &script.init_fn {
            Some(init) => self.call_in(lua, key, script, || {
                init.call::<()>((scene.to_string(), key.entity.to_string()))
            }),
            None => Ok(()),
        };
        let state = match result {
            Ok(()) => Init::Done,
            Err(e) => {
                LOGGER.error(format!(
                    "Script init() error for entity {} ({}): {}. \
                     The entity's script is paused until the file changes.",
                    key.entity,
                    self.path(key.script).display(),
                    e
                ));
                Init::Failed
            }
        };
        if let Some(instance) = self.host.borrow_mut().instances.get_mut(&key) {
            instance.init = state;
        }
        state == Init::Done
    }

    /// Call the function `name` of an instance's script with `args`, as the
    /// instance, its `init` first if it hasn't run (an entity spawned this
    /// frame). `None` when the script has no such function, or its `init`
    /// failed.
    pub(crate) fn call_function(
        &self,
        lua: &Lua,
        key: InstanceKey,
        scene: Uuid,
        name: &str,
        args: MultiValue,
    ) -> mlua::Result<Option<MultiValue>> {
        let Some(script) = self.script(key.script) else {
            return Ok(None);
        };
        let function = script
            .env
            .raw_get::<Option<LuaFunction>>(name)
            .ok()
            .flatten();
        let Some(function) = function else {
            return Ok(None);
        };
        if !self.ensure_initialized(lua, key, scene, &script) {
            return Ok(None);
        }
        self.call_in(lua, key, &script, || function.call::<MultiValue>(args))
            .map(Some)
    }
}

/// A script file's environment: a table whose `__index` falls back to the
/// VM globals, so scripts see all bindings while their own top-level
/// definitions don't collide. `self` is `false` there except while one of
/// the file's instances runs. A reload starts from the previous version's
/// variables.
fn new_environment(lua: &Lua, previous: Option<&CompiledScript>) -> mlua::Result<Table> {
    let env = lua.create_table()?;
    env.raw_set("self", false)?;
    let meta = lua.create_table()?;
    meta.set("__index", lua.globals())?;
    env.set_metatable(Some(meta))?;
    if let Some(previous) = previous {
        for pair in previous.env.pairs::<Value, Value>() {
            let (key, value) = pair?;
            let is_self = matches!(&key, Value::String(name) if name.as_bytes() == b"self");
            if !value.is_function() && !is_self {
                env.raw_set(key, value)?;
            }
        }
    }
    Ok(env)
}

//! Script files and their instances, and the modules they require.
//!
//! An entity runs each of its script files as an instance of its own: the
//! file's code and top-level variables are shared by every entity using it,
//! but each instance has its own `self` table and runs its own `init`.
//! [`Runner`] keeps the files and instances and makes every call into
//! scripts. The scripting engine and the bindings that call scripts (`send`,
//! `remove_entity`'s `on_destroy`, timers, `require`) share one, so none
//! of its `RefCell`s is borrowed while Lua runs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::{BuildHasherDefault, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use mlua::{FromLuaMulti, Function as LuaFunction, IntoLuaMulti, Lua, MultiValue, Table, Value};
use uuid::Uuid;

use super::SCRIPT_TIME_LIMIT;
use crate::logger::LOGGER;

/// The time calls into each script file took, and how many there were.
type ScriptProfile = HashMap<ScriptId, (Duration, u32)>;

/// The module files a file's load required, directly or through other
/// modules, each with when it was modified then: the file loads again when
/// one of them changes.
type Stamp = Vec<(PathBuf, Option<SystemTime>)>;

/// The name a script or module file's chunk goes by: its path, marked as
/// a file's, so Lua's messages show `path:line:`, shortened from the start
/// (where they'd show `[string "path"]`, cut at the end). Breakpoints and
/// stacks get the path back with [`chunk_file`].
pub(crate) fn chunk_name(path: &Path) -> String {
    format!("@{}", path.display())
}

/// The file a chunk named by [`chunk_name`] is (other chunks' names as
/// they are).
pub(crate) fn chunk_file(source: &str) -> String {
    source.strip_prefix('@').unwrap_or(source).to_string()
}

/// When a file was last modified, if it can be told.
fn modified_time(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Whether the module files of a `stamp` are as they were, by `files`, the
/// times the module files were modified as last checked.
fn up_to_date(files: &HashMap<PathBuf, Option<SystemTime>>, stamp: &Stamp) -> bool {
    stamp
        .iter()
        .all(|(path, modified)| files.get(path).is_none_or(|now| now == modified))
}

/// A script file of the session, by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScriptId(usize);

/// One entity's instance of one script file, or a global script's (see
/// [`InstanceKey::global`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct InstanceKey {
    pub entity: Uuid,
    pub script: ScriptId,
}

impl InstanceKey {
    /// The entity a global script's instance stands for: none. Global
    /// scripts run for the whole game, not for an entity (see
    /// `global_scripts.rs`); their one instance each lasts the session.
    const GLOBAL: Uuid = Uuid::nil();

    /// A global script's instance.
    pub(crate) fn global(script: ScriptId) -> Self {
        Self {
            entity: Self::GLOBAL,
            script,
        }
    }

    pub(crate) fn is_global(&self) -> bool {
        self.entity == Self::GLOBAL
    }

    /// Whose instance it is, for messages: "entity <id>", or "a global
    /// script".
    pub(crate) fn whose(&self) -> String {
        if self.is_global() {
            "a global script".to_string()
        } else {
            format!("entity {}", self.entity)
        }
    }
}

/// A compiled script file: its environment (holding the file's top-level
/// variables and functions) and lifecycle hooks.
#[derive(Clone)]
pub(crate) struct CompiledScript {
    modified: Option<SystemTime>,
    pub env: Table,
    /// For a file that mentions `self`, so its instances get one: what
    /// calls into its instances. Calls into files without `self` cost
    /// nothing more.
    instance_calls: Option<InstanceCalls>,
    pub init_fn: Option<LuaFunction>,
    pub update_fn: Option<LuaFunction>,
    pub fixed_update_fn: Option<LuaFunction>,
    pub on_collision_fn: Option<LuaFunction>,
    pub on_collision_end_fn: Option<LuaFunction>,
    pub on_destroy_fn: Option<LuaFunction>,
    /// A global script's hook for each scene that starts
    pub on_scene_start_fn: Option<LuaFunction>,
}

/// A script file's functions that call one of its functions as an
/// instance (see [`INSTANCE_CALLS`]).
#[derive(Clone)]
struct InstanceCalls {
    /// `call(me, f, ...)`: any call, returning `f`'s results
    any: LuaFunction,
    /// `hook(me, f, a, b [, c])`: a hook's call (two or three arguments,
    /// results dropped), quicker
    hook: LuaFunction,
}

/// What is known about one script file this session, with the modules its
/// last load required.
enum ScriptSlot {
    Ready(CompiledScript, Stamp),
    /// The file at `modified` doesn't compile or run; the last version that
    /// did (if any) keeps running until the file, or a module it required,
    /// is fixed.
    Broken {
        modified: Option<SystemTime>,
        last_good: Option<CompiledScript>,
        stamp: Stamp,
    },
}

impl ScriptSlot {
    fn usable(&self) -> Option<&CompiledScript> {
        match self {
            ScriptSlot::Ready(script, _) => Some(script),
            ScriptSlot::Broken { last_good, .. } => last_good.as_ref(),
        }
    }

    fn modified(&self) -> Option<SystemTime> {
        match self {
            ScriptSlot::Ready(script, _) => script.modified,
            ScriptSlot::Broken { modified, .. } => *modified,
        }
    }

    fn stamp(&self) -> &Stamp {
        match self {
            ScriptSlot::Ready(_, stamp) | ScriptSlot::Broken { stamp, .. } => stamp,
        }
    }
}

/// A module of the session (see [`Runner::require`]).
enum ModuleSlot {
    /// Its top-level code runs: requiring it now is a loop
    Loading,
    Ready {
        modified: Option<SystemTime>,
        /// What `require` gives
        value: Value,
        /// The modules it required
        stamp: Stamp,
    },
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
    /// By script id: the instance of the file whose call is under way (the
    /// innermost), so a call that fails can put back its caller's `self`
    bound: Vec<Option<InstanceKey>>,
    /// Makes each file's [`InstanceCalls`]
    instance_calls: Option<LuaFunction>,
    instances: HashMap<InstanceKey, Instance, BuildHasherDefault<KeyHasher>>,
    /// The scene the instances belong to (`self.scene_id`)
    scene: Option<Uuid>,
    /// The modules scripts required, by file
    modules: HashMap<PathBuf, ModuleSlot>,
    /// When each module file required this session was modified, as last
    /// checked (see [`Runner::refresh_modules`])
    module_files: HashMap<PathBuf, Option<SystemTime>>,
    /// The files whose top-level code runs, the innermost last, with the
    /// modules each required so far
    loading: Vec<(PathBuf, Stamp)>,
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
    /// While profiling: the time each file's calls took since it was last
    /// taken, and how many there were (calls from other calls count in
    /// their caller's)
    profile: Rc<RefCell<Option<ScriptProfile>>>,
}

impl Runner {
    pub(crate) fn new(deadline: Rc<Cell<Option<Instant>>>) -> Self {
        Self {
            host: Rc::default(),
            current: Rc::default(),
            deadline,
            profile: Rc::default(),
        }
    }

    /// Time the calls into each file (see [`take_profile`](Self::take_profile)), or stop.
    pub(crate) fn set_profiling(&self, on: bool) {
        let mut profile = self.profile.borrow_mut();
        match (on, profile.is_some()) {
            (true, false) => *profile = Some(HashMap::new()),
            (false, _) => *profile = None,
            _ => {}
        }
    }

    /// The time calls into each file took since the last call, and how
    /// many there were, the slowest first; empty when not profiling.
    pub(crate) fn take_profile(&self) -> Vec<(PathBuf, Duration, u32)> {
        let taken: Vec<(ScriptId, (Duration, u32))> = match self.profile.borrow_mut().as_mut() {
            Some(profile) => profile.drain().collect(),
            None => return Vec::new(),
        };
        let mut times: Vec<(PathBuf, Duration, u32)> = taken
            .into_iter()
            .map(|(id, (time, calls))| (self.path(id), time, calls))
            .collect();
        times.sort_by_key(|(_, time, _)| std::cmp::Reverse(*time));
        times
    }

    /// Forget every file and instance: a new session, in a new VM.
    pub(crate) fn reset(&self) {
        *self.host.borrow_mut() = Host::default();
        self.current.set(None);
    }

    /// The function making each file's [`InstanceCalls`], made in `lua` the
    /// first time.
    fn instance_calls(&self, lua: &Lua) -> mlua::Result<LuaFunction> {
        if let Some(function) = &self.host.borrow().instance_calls {
            return Ok(function.clone());
        }
        let function: LuaFunction = lua
            .load(INSTANCE_CALLS)
            .set_name("=[engine]")
            .set_mode(mlua::chunk::ChunkMode::Text)
            .eval()?;
        self.host.borrow_mut().instance_calls = Some(function.clone());
        Ok(function)
    }

    /// Start over in a new scene: every instance is new there (the files
    /// stay loaded).
    pub(crate) fn begin_scene(&self) {
        self.host
            .borrow_mut()
            .instances
            .retain(|key, _| key.is_global());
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
            .retain(|key, _| key.is_global() || exists(key.entity));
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

    /// Load a script file if it's new, or it or a module it required
    /// changed on disk since it was last loaded (modules as last checked by
    /// [`refresh_modules`](Self::refresh_modules)). Errors are logged once
    /// per change; a file that breaks keeps running its last good version.
    pub(crate) fn refresh(&self, lua: &Lua, path: &Path) -> ScriptId {
        let id = self.id(path);
        let modified = modified_time(path);
        let unchanged = {
            let host = self.host.borrow();
            matches!(
                &host.slots[id.0],
                Some(slot) if slot.modified() == modified
                    && up_to_date(&host.module_files, slot.stamp())
            )
        };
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
            self.load(lua, id, path, modified_time(path));
        }
        id
    }

    fn load(&self, lua: &Lua, id: ScriptId, path: &Path, modified: Option<SystemTime>) {
        let previous = self.script(id);
        // No borrow is held while the file's top-level code runs: it may
        // call bindings
        let (result, stamp) = self.compile(lua, path, modified, previous.as_ref());
        let slot = match result {
            Ok(script) => {
                if previous.is_some() {
                    LOGGER.info(format!("Reloaded script {}", path.display()));
                }
                ScriptSlot::Ready(script, stamp)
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
                    stamp,
                }
            }
        };
        let mut host = self.host.borrow_mut();
        if matches!(slot, ScriptSlot::Ready(..)) {
            // Instances whose init failed get another chance
            host.instances
                .retain(|key, instance| key.script != id || instance.init != Init::Failed);
        }
        host.slots[id.0] = Some(slot);
        host.bound[id.0] = None;
    }

    /// Read and run a script file in a fresh environment, with the modules
    /// its top-level code required (even if it failed). On a reload, the
    /// previous version's variables (but not its functions, nor `self`) are
    /// carried over first, so state set up in `init` survives; the file's
    /// top-level code may still overwrite it.
    fn compile(
        &self,
        lua: &Lua,
        path: &Path,
        modified: Option<SystemTime>,
        previous: Option<&CompiledScript>,
    ) -> (Result<CompiledScript, String>, Stamp) {
        self.host
            .borrow_mut()
            .loading
            .push((path.to_path_buf(), Stamp::new()));
        let result = self.compile_loading(lua, path, modified, previous);
        let stamp = self.host.borrow_mut().loading.pop().unwrap_or_default().1;
        (result, stamp)
    }

    /// [`compile`](Self::compile), once the file is among those loading.
    fn compile_loading(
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
                .set_name(chunk_name(path))
                .set_mode(mlua::chunk::ChunkMode::Text)
                .set_environment(env.clone())
                .exec()
        })
        .map_err(|e| format!("Error in script {}: {}", path.display(), e))?;
        let hook = |name: &str| env.raw_get::<Option<LuaFunction>>(name).ok().flatten();
        let instance_calls = if source.contains("self") {
            let (any, hook) = self
                .instance_calls(lua)
                .and_then(|make| make.call::<(LuaFunction, LuaFunction)>(&env))
                .map_err(|e| format!("Error creating script env: {}", e))?;
            Some(InstanceCalls { any, hook })
        } else {
            None
        };
        Ok(CompiledScript {
            modified,
            instance_calls,
            init_fn: hook("init"),
            update_fn: hook("update"),
            fixed_update_fn: hook("fixed_update"),
            on_collision_fn: hook("on_collision"),
            on_collision_end_fn: hook("on_collision_end"),
            on_destroy_fn: hook("on_destroy"),
            on_scene_start_fn: hook("on_scene_start"),
            env,
        })
    }

    /// Check the module files required this session for changes, once a
    /// frame: a script that required a changed one, or a module that did,
    /// loads again when next refreshed or required.
    pub(crate) fn refresh_modules(&self) {
        for (path, modified) in self.host.borrow_mut().module_files.iter_mut() {
            *modified = modified_time(path);
        }
    }

    /// What `require` gives for the module file at `path` (`name` as the
    /// script gave it, `root` the folder modules are in, for messages): its
    /// file runs once a session, in an environment of its own, and again
    /// when it or a module it required changed (see
    /// [`refresh_modules`](Self::refresh_modules)). The value is what it
    /// returns, or its environment (its top-level variables) when that's
    /// nothing. A file loading records it among the modules it requires,
    /// even when it fails, so that file loads again once the module changes.
    pub(crate) fn require(
        &self,
        lua: &Lua,
        path: &Path,
        name: &str,
        root: &Path,
    ) -> mlua::Result<Value> {
        let (modified, reload) = {
            let mut guard = self.host.borrow_mut();
            let host = &mut *guard;
            let modified = *host
                .module_files
                .entry(path.to_path_buf())
                .or_insert_with(|| modified_time(path));
            match host.modules.get(path) {
                Some(ModuleSlot::Loading) => {
                    return Err(loop_error(&host.loading, path, name, root));
                }
                Some(ModuleSlot::Ready {
                    modified: loaded,
                    value,
                    stamp,
                }) if *loaded == modified && up_to_date(&host.module_files, stamp) => {
                    if let Some((_, outer)) = host.loading.last_mut() {
                        outer.push((path.to_path_buf(), modified));
                        outer.extend(stamp.iter().cloned());
                    }
                    return Ok(value.clone());
                }
                slot => {
                    let reload = slot.is_some();
                    host.modules.insert(path.to_path_buf(), ModuleSlot::Loading);
                    host.loading.push((path.to_path_buf(), Stamp::new()));
                    (modified, reload)
                }
            }
        };
        // No borrow is held while the module's top-level code runs
        let result = self.limited(|| run_module(lua, path));
        let mut guard = self.host.borrow_mut();
        let host = &mut *guard;
        let stamp = host.loading.pop().unwrap_or_default().1;
        if let Some((_, outer)) = host.loading.last_mut() {
            outer.push((path.to_path_buf(), modified));
            outer.extend(stamp.iter().cloned());
        }
        match result {
            Ok(value) => {
                if reload {
                    LOGGER.info(format!("Reloaded module {}", path.display()));
                }
                host.modules.insert(
                    path.to_path_buf(),
                    ModuleSlot::Ready {
                        modified,
                        value: value.clone(),
                        stamp,
                    },
                );
                Ok(value)
            }
            Err(e) => {
                host.modules.remove(path);
                Err(e)
            }
        }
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

    /// Call `function` with `args` as the instance `key`: what it makes is
    /// its own, and in its file, `self` is the instance's table meanwhile.
    pub(crate) fn call_as<R: FromLuaMulti>(
        &self,
        lua: &Lua,
        key: InstanceKey,
        function: &LuaFunction,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<R> {
        let binding = {
            let host = self.host.borrow();
            let script = host.slots.get(key.script.0).and_then(Option::as_ref);
            script.and_then(ScriptSlot::usable).and_then(|script| {
                let calls = script.instance_calls.as_ref()?;
                Some((script.env.clone(), calls.any.clone()))
            })
        };
        let binding = binding.as_ref().map(|(env, call)| (env, call));
        self.call_with(lua, key, binding, function, args)
    }

    /// [`call_as`](Self::call_as), for a call into `script`, the instance's
    /// file as loaded, which needs no lookup.
    pub(crate) fn call_in<R: FromLuaMulti>(
        &self,
        lua: &Lua,
        key: InstanceKey,
        script: &CompiledScript,
        function: &LuaFunction,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<R> {
        let binding = (script.instance_calls.as_ref()).map(|calls| (&script.env, &calls.any));
        self.call_with(lua, key, binding, function, args)
    }

    /// Call one of the instance's hooks (`init`, `update`, ...) with its
    /// arguments, two or three ids: [`call_in`](Self::call_in), quicker,
    /// for what every frame calls.
    pub(crate) fn hook_in(
        &self,
        lua: &Lua,
        key: InstanceKey,
        script: &CompiledScript,
        hook: &LuaFunction,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<()> {
        let binding = (script.instance_calls.as_ref()).map(|calls| (&script.env, &calls.hook));
        self.call_with(lua, key, binding, hook, args)
    }

    /// Call `function` as the instance: through one of its file's
    /// [`InstanceCalls`] (given with the file's environment) when the file
    /// uses `self`.
    fn call_with<R: FromLuaMulti>(
        &self,
        lua: &Lua,
        key: InstanceKey,
        binding: Option<(&Table, &LuaFunction)>,
        function: &LuaFunction,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<R> {
        let me = match binding {
            Some(_) => self.self_table(lua, key)?,
            None => None,
        };
        let previous = self.current.replace(Some(key));
        // Calls from Lua into other instances count in their caller's time
        let timed = (previous.is_none() && self.profile.borrow().is_some()).then(Instant::now);
        let result = match (binding, &me) {
            (Some((env, call)), Some(me)) => self.call_bound(key, env, call, me, function, args),
            _ => self.limited(|| function.call(args)),
        };
        self.current.set(previous);
        if let Some(started) = timed
            && let Some(profile) = self.profile.borrow_mut().as_mut()
        {
            let entry = profile.entry(key.script).or_default();
            entry.0 += started.elapsed();
            entry.1 += 1;
        }
        result
    }

    /// The instance's `self` table, made when first needed; `None` when the
    /// instance doesn't exist.
    fn self_table(&self, lua: &Lua, key: InstanceKey) -> mlua::Result<Option<Table>> {
        let (table, scene) = {
            let host = self.host.borrow();
            let Some(instance) = host.instances.get(&key) else {
                return Ok(None);
            };
            (instance.self_table.clone(), host.scene)
        };
        if table.is_some() {
            return Ok(table);
        }
        // Made with no borrow held: allocating can run finalizers
        let table = lua.create_table()?;
        // A global script's runs in every scene, for no entity
        if !key.is_global() {
            table.raw_set("entity_id", key.entity.to_string())?;
            if let Some(scene) = scene {
                table.raw_set("scene_id", scene.to_string())?;
            }
        }
        let mut host = self.host.borrow_mut();
        Ok(host
            .instances
            .get_mut(&key)
            .map(|instance| instance.self_table.get_or_insert(table).clone()))
    }

    /// Call `function` through `call`, one of the file's [`InstanceCalls`],
    /// so its `self` (in `env`) is the instance's table `me` meanwhile. A
    /// script that gave `self` a new table keeps it.
    fn call_bound<R: FromLuaMulti>(
        &self,
        key: InstanceKey,
        env: &Table,
        call: &LuaFunction,
        me: &Table,
        function: &LuaFunction,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<R> {
        // Which instance of the file the call is in, if any (one instance
        // calling another of the same file with `send`)
        let enclosing = self.host.borrow_mut().bound[key.script.0].replace(key);
        let result = self.limited(|| call.call::<(Value, R)>((me, function, args)));
        self.host.borrow_mut().bound[key.script.0] = enclosing;
        let (replaced, result) = match result {
            Ok((replaced, value)) => (replaced, Ok(value)),
            Err(e) => (self.put_back_self(env, me, enclosing), Err(e)),
        };
        if let Value::Table(table) = replaced
            && let Some(instance) = self.host.borrow_mut().instances.get_mut(&key)
        {
            instance.self_table = Some(table);
        }
        result
    }

    /// After a call that raised an error, so didn't get to put back the
    /// `self` it found in `env`: puts back the enclosing instance's, or
    /// `false` outside instances. Returns the table the call left as `self`
    /// if it isn't `me`.
    fn put_back_self(&self, env: &Table, me: &Table, enclosing: Option<InstanceKey>) -> Value {
        let left = match env.raw_get::<Value>("self") {
            Ok(Value::Table(table)) if &table != me => Value::Table(table),
            _ => Value::Nil,
        };
        let outer = enclosing.and_then(|key| {
            let host = self.host.borrow();
            host.instances.get(&key)?.self_table.clone()
        });
        // Failing here too (out of memory), the call's error says more
        let _ = match outer {
            Some(table) => env.raw_set("self", table),
            None => env.raw_set("self", false),
        };
        left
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
            // A global script's: init(scene_id), the first scene's
            Some(init) if key.is_global() => {
                self.hook_in(lua, key, script, init, scene.to_string())
            }
            Some(init) => self.hook_in(
                lua,
                key,
                script,
                init,
                (scene.to_string(), key.entity.to_string()),
            ),
            None => Ok(()),
        };
        let state = match result {
            Ok(()) => Init::Done,
            Err(e) => {
                LOGGER.error(format!(
                    "Script init() error for {} ({}): {}. \
                     Its other hooks wait until the file changes.",
                    key.whose(),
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
        self.call_in::<MultiValue>(lua, key, &script, &function, args)
            .map(Some)
    }
}

/// Makes, for a script file's environment `env`, the [`InstanceCalls`]
/// that call one of the file's functions as an instance. `call(me, f, ...)`
/// sets `self` in `env` to the instance's table `me`, calls `f(...)`, and
/// puts back the `self` it found (the calling instance's, or `false`). It
/// returns the table `self` was left as if the script replaced `me` (nil
/// otherwise), then `f`'s results. `hook(me, f, a, b [, c])` does the same
/// for a hook, with no variable arguments to pass along, which is quicker.
///
/// Binding `self` in Lua costs little, where from Rust every table write
/// would be a protected call of its own (mlua's guard while a memory limit
/// is set). `self` is never nil in `env` (`false` outside instances): a key
/// set to nil and back every call makes Lua rebuild the table again and
/// again as its garbage collector clears the key. Being always there, it's
/// found by plain indexing, without metamethods.
const INSTANCE_CALLS: &str = r#"
return function(env)
    local function finish(before, me, ...)
        local after = env.self
        env.self = before
        if after == me then
            after = nil
        end
        return after, ...
    end
    local function call(me, f, ...)
        local before = env.self
        env.self = me
        return finish(before, me, f(...))
    end
    local function hook(me, f, a, b, c)
        local before = env.self
        env.self = me
        if c == nil then
            f(a, b)
        else
            f(a, b, c)
        end
        local after = env.self
        env.self = before
        if after ~= me then
            return after
        end
    end
    return call, hook
end
"#;

/// Run a module file in an environment of its own (falling back to the VM
/// globals, like a script's, without `self`): what `require` gives.
fn run_module(lua: &Lua, path: &Path) -> mlua::Result<Value> {
    let source = std::fs::read(path).map_err(|e| {
        mlua::Error::runtime(format!("can't read module {}: {}", path.display(), e))
    })?;
    let env = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.set("__index", lua.globals())?;
    env.set_metatable(Some(meta))?;
    let results: MultiValue = lua
        .load(&source)
        .set_name(chunk_name(path))
        .set_mode(mlua::chunk::ChunkMode::Text)
        .set_environment(env.clone())
        .call(())?;
    Ok(match results.into_iter().next() {
        None | Some(Value::Nil) => Value::Table(env),
        Some(value) => value,
    })
}

/// The error of a module required while it loads: the files from its own
/// load to the one requiring it again, each requiring the next.
fn loop_error(loading: &[(PathBuf, Stamp)], path: &Path, name: &str, root: &Path) -> mlua::Error {
    let start = loading
        .iter()
        .position(|(file, _)| file == path)
        .unwrap_or(0);
    let shown = |file: &Path| {
        file.strip_prefix(root)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let chain: Vec<String> = loading[start..]
        .iter()
        .map(|(file, _)| shown(file))
        .chain(std::iter::once(shown(path)))
        .collect();
    mlua::Error::runtime(format!(
        "require(\"{}\"): modules require each other in a loop: {}",
        name,
        chain.join(" -> ")
    ))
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

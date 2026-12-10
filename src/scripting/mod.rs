//! Lua 5.4 scripting: per-entity scripts and the engine bindings they call.
//!
//! See `docs/scripting.md` for the script-facing API.

use std::cell::{Cell, Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use instances::{CompiledScript, InstanceKey, Runner, ScriptId, chunk_file};
use mlua::{HookTriggers, Lua, LuaOptions, StdLib, VmState};
use uuid::Uuid;

use crate::audio::AudioEngine;
use crate::input::InputHandler;
use crate::logger::LOGGER;
use crate::physics::PhysicsEngine;
use crate::render::{CameraRig, GameFonts, HudItem, HudText, ParticleBurst, Transition};
use crate::save::SaveData;
use crate::scene::{Scene, SceneManager};

mod audio_bindings;
mod button_focus;
mod camera_bindings;
mod clip_bindings;
mod entity_bindings;
mod global_scripts;
mod input_bindings;
mod instances;
mod module_bindings;
mod path_bindings;
mod physics_bindings;
mod render_bindings;
mod save_bindings;
mod scene_bindings;
mod script_bindings;
mod tilemap_bindings;
mod timers;
mod ui_bindings;
mod widgets;
mod window_bindings;

pub use module_bindings::{DATA_FILE_FOLDER, MODULE_FOLDER};
pub use timers::{EASES, Ease, MAX_TIMERS};
pub use window_bindings::CURSORS;

/// Fastest the game can run: `set_time_scale` takes 0 (paused) to this.
pub const MAX_TIME_SCALE: f32 = 10.0;

/// Longest a single call into a script (a hook, or a file's top-level
/// code) may run before it is aborted with an error. Guards the editor
/// against infinite loops.
const SCRIPT_TIME_LIMIT: Duration = Duration::from_secs(1);

/// Upper bound on the memory a play session's scripts may allocate.
const SCRIPT_MEMORY_LIMIT: usize = 256 * 1024 * 1024;

/// How often (in VM instructions) the time limit is checked.
const TIME_CHECK_INTERVAL: u32 = 10_000;

/// Standard libraries available to scripts. Notably absent: `io`,
/// `package` (the engine's own `require` loads the project's modules) and
/// `debug`; `os` is reduced to its clock functions by [`SANDBOX_PRELUDE`].
fn script_libs() -> StdLib {
    StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8 | StdLib::COROUTINE | StdLib::OS
}

/// Runs once in every new VM: restricts what scripts can reach.
const SANDBOX_PRELUDE: &str = r#"
local os_clock, os_time, os_date, os_difftime = os.clock, os.time, os.date, os.difftime
os = { clock = os_clock, time = os_time, date = os_date, difftime = os_difftime }
dofile = nil
loadfile = nil
local raw_load = load
load = function(chunk, name, mode, env)
    return raw_load(chunk, name, "t", env)
end
"#;

/// A scene's script instances, grouped by script file: `files` lists each
/// file once, and `instances` pairs every scripted entity with the index of
/// each of its files, in the entity's order (so an entity's instances are
/// next to each other), so per-file work happens once.
struct ScriptedEntities {
    files: Vec<PathBuf>,
    instances: Vec<(Uuid, usize)>,
}

impl ScriptedEntities {
    fn of(scene: &Scene) -> Self {
        let mut files: Vec<PathBuf> = Vec::new();
        let mut index: HashMap<&Path, usize> = HashMap::new();
        let mut instances = Vec::with_capacity(scene.entities.len());
        for (id, entity) in &scene.entities {
            // Inactive entities' scripts wait (their init too)
            if entity.scripts.is_empty() || !scene.is_active(entity) {
                continue;
            }
            for path in &entity.scripts {
                let file = *index.entry(path.as_path()).or_insert_with(|| {
                    files.push(path.clone());
                    files.len() - 1
                });
                instances.push((*id, file));
            }
        }
        Self { files, instances }
    }
}

/// Lua scripting engine.
///
/// - [`start_session`](Self::start_session) is called when the game starts
///   playing: it creates a fresh, sandboxed VM, sets up globals and registers
///   all engine bindings, which capture shared `Rc<RefCell<...>>` handles to
///   the runtime's subsystems.
/// - Every frame the runtime calls [`update_global_time`](Self::update_global_time),
///   [`bind_keys_pressed`](Self::bind_keys_pressed) and
///   [`run_scripts_for_scene`](Self::run_scripts_for_scene), and after each
///   physics step [`dispatch_collision_events`](Self::dispatch_collision_events).
///
/// Each script file runs in its own environment table whose `__index` falls
/// back to the VM globals, so scripts see all bindings while their own
/// top-level definitions don't collide. Each entity runs each of its files
/// as an instance of its own, with its own `self` (see docs/scripting.md).
pub struct LuaScripting {
    lua: Lua,
    accumulated_time: f64,
    // Script files and their instances, and every call into them
    runner: Runner,
    scene_manager: Option<Rc<RefCell<SceneManager>>>,
    physics_engine: Option<Rc<RefCell<PhysicsEngine>>>,
    // Contact sets after the previous dispatch, for edge-triggered on_collision
    previous_contacts: HashMap<Uuid, HashSet<Uuid>>,
    // Set by the end_game() binding; polled by the runtime
    game_stop_requested: Rc<Cell<bool>>,
    // Set by the change_scene() binding; polled by the runtime
    scene_change_request: Rc<Cell<Option<SceneChange>>>,
    // What scripts drew over the game this frame (draw_text, draw_rect,
    // ...), painted by the runtime
    hud: Rc<RefCell<Vec<HudItem>>>,
    // What they drew in the world this frame (the same with world = true)
    world_hud: Rc<RefCell<Vec<HudItem>>>,
    // The game's font files, given to egui as they're first used
    fonts: Rc<RefCell<GameFonts>>,
    // The egui context the game is drawn with, set every frame by the
    // runtime: measure_text lays text out with its fonts
    egui_context: Rc<RefCell<Option<egui::Context>>>,
    // Bursts scripts asked for with emit_particles, for the runtime to take
    particle_bursts: Rc<RefCell<Vec<ParticleBurst>>>,
    // Which widget (`button`, `slider`, ...) has the keyboard and gamepad
    // focus
    button_focus: Rc<RefCell<button_focus::ButtonFocus>>,
    // What widgets share: layouts, style, popups, their state by id
    ui: Rc<RefCell<widgets::Ui>>,
    // The widget bindings' shared state, for the pass drawing UI elements
    widgets: Option<widgets::Shared>,
    // The UI elements' buttons clicked in the last frame (ui_clicked)
    ui_clicks: Rc<RefCell<std::collections::HashSet<Uuid>>>,
    // What save_data / load_data read and write (see set_save_data)
    save_data: Rc<RefCell<SaveData>>,
    // Entity and scene ids as Lua strings, for hook arguments: creating
    // them for every call costs far more than the calls themselves
    id_strings: HashMap<Uuid, mlua::LuaString>,
    // When the running script call must be aborted (see SCRIPT_TIME_LIMIT)
    deadline: Rc<Cell<Option<Instant>>>,
    // The lines scripts stop at (see set_breakpoints), and the first one
    // reached since the hit was last taken
    breakpoints: Rc<RefCell<Breakpoints>>,
    // accumulated_time, for bindings (timers are due at a time)
    clock: Rc<Cell<f64>>,
    // Timers and tweens (see timers.rs)
    scheduler: Rc<RefCell<timers::Scheduler>>,
    // Moves the active scene's camera (camera_follow, camera_shake)
    camera_rig: Rc<RefCell<CameraRig>>,
    // The frame's time step, as given to update_global_time
    frame_dt: f32,
    // How fast game time goes by (set_time_scale): 0 pauses it
    time_scale: Rc<Cell<f32>>,
    // What scripts ask of the game's window (quit, fullscreen, size,
    // cursor), applied by the runtime
    window: Rc<RefCell<window_bindings::GameWindow>>,
    // The project's global scripts (see global_scripts.rs), which `send`
    // reaches by name
    global_scripts: Rc<RefCell<Vec<PathBuf>>>,
    // A scene started since the global scripts last ran: their
    // on_scene_start is due
    global_scene_started: bool,
}

/// A scene change a script asked for with `change_scene`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneChange {
    pub scene: Uuid,
    /// How the screen goes from one scene to the other; `None` cuts
    pub transition: Option<Transition>,
}

/// The playing scene's id, and one of its entities, for the binding
/// `function`; an error naming it when the entity isn't there.
pub(crate) fn playing_entity<'a>(
    manager: &'a mut SceneManager,
    function: &str,
    entity_id: &str,
) -> mlua::Result<(Uuid, &'a mut crate::scene::Entity)> {
    let entity_uuid = parse_uuid(entity_id, "entity")?;
    let error = |message: String| mlua::Error::external(format!("{}: {}", function, message));
    let scene_id = manager
        .active_scene
        .ok_or_else(|| error("no scene is playing".to_string()))?;
    let entity = manager
        .get_scene_mut(scene_id)
        .and_then(|scene| scene.get_entity_mut(entity_uuid).ok())
        .ok_or_else(|| error(format!("entity {} isn't in the playing scene", entity_uuid)))?;
    Ok((scene_id, entity))
}

/// The playing scene and the id of an entity of it, for a binding about
/// that entity: errors name `function`, like [`playing_entity`]'s.
pub(crate) fn playing_scene<'a>(
    manager: &'a mut SceneManager,
    function: &str,
    entity_id: &str,
) -> mlua::Result<(&'a mut Scene, Uuid)> {
    let entity_uuid = parse_uuid(entity_id, "entity")?;
    let error = |message: String| mlua::Error::external(format!("{}: {}", function, message));
    let scene_id = manager
        .active_scene
        .ok_or_else(|| error("no scene is playing".to_string()))?;
    let scene = manager
        .get_scene_mut(scene_id)
        .filter(|scene| scene.entities.contains_key(&entity_uuid))
        .ok_or_else(|| error(format!("entity {} isn't in the playing scene", entity_uuid)))?;
    Ok((scene, entity_uuid))
}

pub(crate) fn parse_uuid(value: &str, what: &str) -> Result<Uuid, mlua::Error> {
    Uuid::parse_str(value)
        .map_err(|e| mlua::Error::external(format!("Invalid {} UUID '{}': {}", what, value, e)))
}

/// Parse a script without running it. Returns a one-line, human-readable
/// description of the first syntax error (`line N: ...`), or `None` if the
/// source parses.
pub fn check_syntax(source: &str) -> Option<String> {
    let lua = Lua::new();
    let result = lua.load(source).set_name("script").into_function();
    match result {
        Ok(_) => None,
        Err(e) => {
            let message = e.to_string();
            // mlua reports `[string "script"]:LINE: message`; make it friendlier
            let message = message.replace("[string \"script\"]:", "line ");
            // Keep only the first line of the (possibly multi-line) report
            Some(message.lines().next().unwrap_or(&message).to_string())
        }
    }
}

/// The time calls into a script file took (see
/// [`LuaScripting::take_script_times`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptTime {
    pub file: PathBuf,
    pub time: std::time::Duration,
    pub calls: u32,
}

/// A call on the stack when a breakpoint was reached.
#[derive(Clone, Debug, PartialEq)]
pub struct StackFrame {
    /// The function's name, when Lua knows it from the call (a local's, a
    /// global's); not for hooks the engine calls (`update`)
    pub function: Option<String>,
    /// The file (or chunk) it's in
    pub source: String,
    /// The line it's at
    pub line: Option<usize>,
    /// The line the function's definition starts at
    pub defined: Option<usize>,
}

/// A breakpoint a script reached: where, and the calls that led there,
/// innermost first.
#[derive(Clone, Debug, PartialEq)]
pub struct BreakpointHit {
    pub file: PathBuf,
    pub line: usize,
    pub stack: Vec<StackFrame>,
}

/// Most calls a breakpoint's stack lists.
const MAX_STACK: usize = 32;

/// The lines scripts stop at, by line then file name (as scripts are
/// loaded), and the first reached.
#[derive(Debug, Default)]
struct Breakpoints {
    lines: HashMap<usize, HashSet<String>>,
    hit: Option<BreakpointHit>,
}

impl Breakpoints {
    /// A script reached `line` (in `debug`'s function): keep it if it's a
    /// breakpoint and none was reached yet.
    fn reach(&mut self, lua: &Lua, debug: &mlua::debug::Debug, line: usize) {
        if self.hit.is_some() {
            return;
        }
        let Some(files) = self.lines.get(&line) else {
            return;
        };
        let Some(source) = debug.source().source.map(|source| chunk_file(&source)) else {
            return;
        };
        if !files.contains(&source) {
            return;
        }
        let stack = (0..MAX_STACK)
            .map_while(|level| {
                lua.inspect_stack(level, |frame| {
                    let source = frame.source();
                    StackFrame {
                        function: frame.names().name.map(|name| name.into_owned()),
                        source: source
                            .source
                            .map_or_else(String::new, |source| chunk_file(&source)),
                        line: frame.current_line(),
                        defined: source.line_defined,
                    }
                })
            })
            .collect();
        self.hit = Some(BreakpointHit {
            file: PathBuf::from(source),
            line,
            stack,
        });
    }
}

impl Default for LuaScripting {
    fn default() -> Self {
        Self::new()
    }
}

impl LuaScripting {
    pub fn new() -> Self {
        let deadline = Rc::new(Cell::new(None));
        LuaScripting {
            lua: Lua::new(),
            accumulated_time: 0.0,
            runner: Runner::new(Rc::clone(&deadline)),
            scene_manager: None,
            physics_engine: None,
            previous_contacts: HashMap::new(),
            game_stop_requested: Rc::new(Cell::new(false)),
            scene_change_request: Rc::new(Cell::new(None)),
            camera_rig: Rc::new(RefCell::new(CameraRig::new())),
            frame_dt: 0.0,
            time_scale: Rc::new(Cell::new(1.0)),
            hud: Rc::new(RefCell::new(Vec::new())),
            world_hud: Rc::new(RefCell::new(Vec::new())),
            fonts: Rc::default(),
            egui_context: Rc::default(),
            particle_bursts: Rc::new(RefCell::new(Vec::new())),
            button_focus: Rc::new(RefCell::new(button_focus::ButtonFocus::default())),
            ui: Rc::new(RefCell::new(widgets::Ui::default())),
            widgets: None,
            ui_clicks: Rc::new(RefCell::new(std::collections::HashSet::new())),
            save_data: Rc::new(RefCell::new(SaveData::in_memory())),
            id_strings: HashMap::new(),
            deadline,
            breakpoints: Rc::default(),
            clock: Rc::new(Cell::new(0.0)),
            scheduler: Rc::new(RefCell::new(timers::Scheduler::default())),
            window: Rc::default(),
            global_scripts: Rc::default(),
            global_scene_started: false,
        }
    }

    /// What scripts drew over the game (`draw_text`, `draw_rect`,
    /// `draw_image`, `button`) since the current frame's scripts started,
    /// in drawing order.
    pub fn hud(&self) -> Ref<'_, Vec<HudItem>> {
        self.hud.borrow()
    }

    /// What scripts drew in the world (`draw_text` and the others with
    /// `world = true`) since the current frame's scripts started, in
    /// drawing order; positions and sizes are in world units.
    pub fn world_drawings(&self) -> Ref<'_, Vec<HudItem>> {
        self.world_hud.borrow()
    }

    /// Forget what scripts drew, as a frame starts.
    fn clear_drawings(&self) {
        self.hud.borrow_mut().clear();
        self.world_hud.borrow_mut().clear();
        self.ui.borrow_mut().begin_frame();
    }

    /// End a frame's drawing: open popups go over everything scripts drew,
    /// and layouts left open are reported.
    fn finish_drawings(&self) {
        let problem = self.ui.borrow_mut().end_frame(&mut self.hud.borrow_mut());
        if let Some(problem) = problem {
            LOGGER.error(problem);
        }
    }

    /// The game's font files (see [`GameFonts`]), for painting what
    /// scripts drew.
    pub fn fonts(&self) -> Rc<RefCell<GameFonts>> {
        Rc::clone(&self.fonts)
    }

    /// The egui context the game is drawn with this frame, which
    /// `measure_text` lays text out with: the runtime sets it every frame,
    /// before scripts run.
    pub fn set_egui_context(&self, ctx: &egui::Context) {
        let mut context = self.egui_context.borrow_mut();
        if context.as_ref() != Some(ctx) {
            *context = Some(ctx.clone());
        }
    }

    /// The texts among what scripts drew this frame (see [`hud`](Self::hud)).
    pub fn hud_texts(&self) -> Vec<HudText> {
        self.hud
            .borrow()
            .iter()
            .filter_map(|item| match item {
                HudItem::Text(text) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// The particle bursts scripts asked for since the last call (with
    /// `emit_particles`), for the render engine.
    pub fn take_particle_bursts(&self) -> Vec<ParticleBurst> {
        std::mem::take(&mut *self.particle_bursts.borrow_mut())
    }

    /// Use `save_data` for the `save_data` / `load_data` bindings of the
    /// sessions started from now on (by default, save data in memory).
    pub fn set_save_data(&mut self, save_data: Rc<RefCell<SaveData>>) {
        self.save_data = save_data;
    }

    /// The session's Lua VM, e.g. to inspect globals in tests.
    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    /// Start a fresh scripting session: new sandboxed VM, fresh globals,
    /// all engine bindings registered, and a copy of the scenes as they are
    /// now, which `spawn` copies templates from. Called when the game starts
    /// playing.
    pub fn start_session(
        &mut self,
        scene_manager: Rc<RefCell<SceneManager>>,
        physics_engine: Rc<RefCell<PhysicsEngine>>,
        input_handler: Rc<RefCell<InputHandler>>,
        audio_engine: Rc<RefCell<AudioEngine>>,
    ) -> Result<(), mlua::Error> {
        self.lua = self.new_sandboxed_vm()?;
        self.id_strings.clear();
        self.runner.reset();
        // A breakpoint reached in the last game doesn't pause this one
        self.breakpoints.borrow_mut().hit = None;
        self.previous_contacts.clear();
        self.clear_drawings();
        // Font files are read again: they may have changed since
        self.fonts.borrow_mut().clear();
        self.particle_bursts.borrow_mut().clear();
        *self.button_focus.borrow_mut() = button_focus::ButtonFocus::default();
        self.ui.borrow_mut().reset();
        *self.scheduler.borrow_mut() = timers::Scheduler::default();
        self.camera_rig.borrow_mut().reset();
        self.time_scale.set(1.0);
        self.accumulated_time = 0.0;
        self.clock.set(0.0);
        self.scene_manager = Some(Rc::clone(&scene_manager));
        self.physics_engine = Some(Rc::clone(&physics_engine));
        self.game_stop_requested.set(false);
        self.scene_change_request.set(None);
        *self.window.borrow_mut() = window_bindings::GameWindow::default();
        self.global_scene_started = true;

        let globals = self.lua.globals();
        globals.set("accumulated_time", 0.0)?;
        globals.set("delta_time", 0.0)?;
        globals.set("real_delta_time", 0.0)?;

        // script_state.state is the persistent, shared store for script data
        let script_state = self.lua.create_table()?;
        script_state.set("state", self.lua.create_table()?)?;
        globals.set("script_state", script_state)?;

        globals.set("keys_pressed", self.lua.create_table()?)?;

        // end_game(): scripts call this to stop the running game (e.g. on
        // player death). The runtime polls the flag after scripts run.
        let stop_flag = Rc::clone(&self.game_stop_requested);
        let end_game = self.lua.create_function(move |_, ()| {
            stop_flag.set(true);
            Ok(())
        })?;
        globals.set("end_game", end_game)?;

        // set_time_scale(scale): how fast game time goes by from the next
        // frame on: 0 pauses the game (scripts' update hooks still run, for
        // a pause menu), 0.5 is slow motion, up to MAX_TIME_SCALE. Back to 1
        // when the game stops.
        let time_scale = Rc::clone(&self.time_scale);
        let set_time_scale = self.lua.create_function(move |_, scale: f32| {
            check_time_scale(scale)
                .map(|scale| time_scale.set(scale))
                .map_err(|e| mlua::Error::external(format!("set_time_scale: {}", e)))
        })?;
        globals.set("set_time_scale", set_time_scale)?;

        // get_time_scale() -> how fast game time goes by
        let time_scale = Rc::clone(&self.time_scale);
        let get_time_scale = self
            .lua
            .create_function(move |_, ()| Ok(time_scale.get()))?;
        globals.set("get_time_scale", get_time_scale)?;

        self.register_physics_bindings(&physics_engine, &scene_manager)?;
        self.register_path_bindings(&physics_engine, &scene_manager)?;
        self.register_input_bindings(&input_handler)?;
        self.register_scene_bindings(&scene_manager, &physics_engine)?;
        self.register_tilemap_bindings(&scene_manager, &physics_engine)?;
        self.register_audio_bindings(&audio_engine, &scene_manager)?;
        self.register_render_bindings(&scene_manager)?;
        self.register_clip_bindings(&scene_manager)?;
        self.register_ui_bindings()?;
        self.register_widget_bindings(&input_handler)?;
        let save_data = Rc::clone(&self.save_data);
        self.register_save_bindings(&save_data)?;
        self.register_timer_bindings()?;
        self.register_camera_bindings(&scene_manager)?;
        self.register_script_bindings(&scene_manager)?;
        self.register_entity_bindings(&scene_manager, &physics_engine)?;
        self.register_module_bindings()?;
        self.register_window_bindings()?;

        LOGGER.info("Lua scripting session started");
        Ok(())
    }

    /// A VM with only the [`script_libs`], a memory limit, `print` routed to
    /// the editor console, and the time limit hook installed.
    fn new_sandboxed_vm(&self) -> Result<Lua, mlua::Error> {
        let lua = Lua::new_with(script_libs(), LuaOptions::default())?;
        lua.load(SANDBOX_PRELUDE).set_name("sandbox").exec()?;
        lua.set_memory_limit(SCRIPT_MEMORY_LIMIT)?;

        let print = lua.create_function(|_, args: mlua::Variadic<mlua::Value>| {
            let parts: Vec<String> = args
                .iter()
                .map(|value| {
                    value
                        .to_string()
                        .unwrap_or_else(|_| value.type_name().to_string())
                })
                .collect();
            LOGGER.info(parts.join("\t"));
            Ok(())
        })?;
        lua.globals().set("print", print)?;

        self.install_hook(&lua)?;
        Ok(lua)
    }

    /// The hook every Lua call runs under: the time limit, checked every
    /// few instructions, and with breakpoints, every line checked against
    /// them. A global hook (unlike a per-thread one) is inherited by
    /// coroutines that scripts create, so they can't escape either.
    fn install_hook(&self, lua: &Lua) -> mlua::Result<()> {
        let deadline = Rc::clone(&self.deadline);
        let breakpoints = Rc::clone(&self.breakpoints);
        let mut triggers = HookTriggers::new().every_nth_instruction(TIME_CHECK_INTERVAL);
        if !self.breakpoints.borrow().lines.is_empty() {
            triggers = triggers.every_line();
        }
        lua.set_global_hook(triggers, move |lua, debug| {
            if debug.event() == mlua::debug::DebugEvent::Line {
                if let Some(line) = debug.current_line() {
                    breakpoints.borrow_mut().reach(lua, debug, line);
                }
                return Ok(VmState::Continue);
            }
            match deadline.get() {
                Some(deadline) if Instant::now() > deadline => Err(mlua::Error::runtime(format!(
                    "script ran for more than {} s (infinite loop?)",
                    SCRIPT_TIME_LIMIT.as_secs()
                ))),
                _ => Ok(VmState::Continue),
            }
        })
    }

    /// Stop at these lines of these script files (1 the first line): the
    /// first one a frame's scripts reach is kept, with the calls that led
    /// there, for [`take_breakpoint_hit`](Self::take_breakpoint_hit). The
    /// scripts run on (Lua can't wait in the middle of a call): the runtime
    /// pauses after the frame. Every line is checked while there are
    /// breakpoints, which slows scripts down.
    pub fn set_breakpoints(&mut self, lines: &[(PathBuf, usize)]) -> mlua::Result<()> {
        {
            let mut breakpoints = self.breakpoints.borrow_mut();
            breakpoints.lines.clear();
            for (file, line) in lines {
                breakpoints
                    .lines
                    .entry(*line)
                    .or_default()
                    .insert(file.display().to_string());
            }
        }
        self.install_hook(&self.lua)
    }

    /// The first breakpoint scripts reached since the last call, if any.
    pub fn take_breakpoint_hit(&self) -> Option<BreakpointHit> {
        self.breakpoints.borrow_mut().hit.take()
    }

    /// Time the calls into each script file, or stop (see
    /// [`take_script_times`](Self::take_script_times)).
    pub fn set_script_profiling(&mut self, on: bool) {
        self.runner.set_profiling(on);
    }

    /// While profiling, the time calls into each script file took since the
    /// last call (a call from a script into another counts in its caller's)
    /// and how many there were, the slowest first.
    pub fn take_script_times(&self) -> Vec<ScriptTime> {
        self.runner
            .take_profile()
            .into_iter()
            .map(|(file, time, calls)| ScriptTime { file, time, calls })
            .collect()
    }

    /// Returns true (once) if a script requested the game to stop since the
    /// last call. Clears the flag.
    pub fn take_game_stop_request(&self) -> bool {
        self.game_stop_requested.replace(false)
    }

    /// Whether a script called `quit()` this session.
    pub fn quit_requested(&self) -> bool {
        self.window.borrow().quit_requested()
    }

    /// Apply what scripts asked of the window since the last call
    /// (fullscreen, its size, closing it after `quit()`): to the window
    /// through `ctx` if the game has it to itself (`owned`), else only to
    /// what `is_fullscreen` and `get_window_size` say. `area` is where the
    /// game is drawn: the window's size, or in the editor its view's.
    pub fn apply_window(&self, ctx: &egui::Context, area: egui::Rect, owned: bool) {
        self.window.borrow_mut().apply(ctx, area, owned);
    }

    /// The mouse cursor scripts want over the game (`set_cursor`), unless
    /// it's the default one.
    pub fn game_cursor(&self) -> Option<egui::CursorIcon> {
        self.window.borrow().cursor()
    }

    /// The scene change a script asked for with `change_scene` since the
    /// last call (the last request wins), if any. Clears the request.
    pub fn take_scene_change_request(&self) -> Option<SceneChange> {
        self.scene_change_request.take()
    }

    /// Start over in a newly activated scene: forget the previous scene's
    /// script instances (their `self`, which ran `init`), contacts and the
    /// text drawn this frame. The VM, its globals (`script_state`) and the
    /// loaded script files carry over. Called by the runtime when it
    /// switches scenes.
    pub fn begin_scene(&mut self) {
        self.runner.begin_scene();
        self.previous_contacts.clear();
        self.id_strings.clear();
        self.clear_drawings();
        self.particle_bursts.borrow_mut().clear();
        *self.button_focus.borrow_mut() = button_focus::ButtonFocus::default();
        // Widgets keep their style; their state is the previous scene's
        let style = self.ui.borrow().style.clone();
        self.ui.borrow_mut().reset();
        self.ui.borrow_mut().style = style;
        // Timers and tweens belong to the previous scene's entities (but
        // the global scripts' timers), and so does what the camera followed
        self.scheduler.borrow_mut().begin_scene();
        self.camera_rig.borrow_mut().reset();
        self.global_scene_started = true;
    }

    /// How many timers and tweens scripts made are waiting (`after`,
    /// `every`, `tween`).
    pub fn timer_count(&self) -> usize {
        self.scheduler.borrow().len()
    }

    /// Advance the game clock: `accumulated_time` grows by `delta_time`
    /// (game time), and real time by the same.
    pub fn update_global_time(&mut self, delta_time: f32) -> Result<(), String> {
        self.update_time(delta_time, delta_time)
    }

    /// Advance the clocks by a frame: `accumulated_time` grows by
    /// `delta_time`, the frame's game time (see
    /// [`time_scale`](Self::time_scale)), and `real_delta_time` is the
    /// frame's real time.
    pub fn update_time(&mut self, delta_time: f32, real_delta_time: f32) -> Result<(), String> {
        self.accumulated_time += f64::from(delta_time);
        self.clock.set(self.accumulated_time);
        self.frame_dt = delta_time;
        let globals = self.lua.globals();
        globals
            .set("accumulated_time", self.accumulated_time)
            .and_then(|_| globals.set("delta_time", f64::from(delta_time)))
            .and_then(|_| globals.set("real_delta_time", f64::from(real_delta_time)))
            .map_err(|e| e.to_string())
    }

    /// How fast game time goes by, as scripts set it with
    /// `set_time_scale`: 0 pauses the game, 1 is real time.
    pub fn time_scale(&self) -> f32 {
        self.time_scale.get()
    }

    /// Set how fast game time goes by: 0 (paused) to [`MAX_TIME_SCALE`].
    pub fn set_time_scale(&self, scale: f32) -> Result<(), String> {
        self.time_scale.set(check_time_scale(scale)?);
        Ok(())
    }

    /// Refresh the `keys_pressed` array global from the input handler.
    /// Move the keyboard and gamepad focus among the buttons scripts drew
    /// last frame, for this frame's input (see `button`). Called every
    /// frame before scripts run.
    /// Whether a text field (`text_field`) has the keyboard this frame,
    /// once [`update_button_focus`](Self::update_button_focus) has moved
    /// the focus: the game mustn't see the keys.
    pub fn text_field_has_keyboard(&self) -> bool {
        self.button_focus.borrow().typing()
    }

    /// Whether Esc or gamepad B close an open dropdown's list this frame:
    /// the game mustn't see them then (`InputHandler::withhold_key`).
    pub fn popup_takes_back_press(&self, input_handler: &InputHandler) -> bool {
        self.ui.borrow_mut().dismiss_popup(input_handler)
    }

    pub fn update_button_focus(&self, input_handler: &InputHandler) {
        let ui = self.ui.borrow();
        self.button_focus
            .borrow_mut()
            .begin_frame(input_handler, ui.popup());
    }

    pub fn bind_keys_pressed(&self, input_handler: &InputHandler) -> Result<(), mlua::Error> {
        let keys_pressed_table = self
            .lua
            .create_sequence_from(input_handler.get_all_active_inputs())?;
        self.lua.globals().set("keys_pressed", keys_pressed_table)?;
        Ok(())
    }

    /// Run the `update` function of every script instance in the scene,
    /// each entity's in the order of its scripts. This starts a frame: text
    /// drawn during the previous one is cleared first.
    ///
    /// The instances are snapshotted first, so scripts can safely add or
    /// remove entities while running. A failing script is logged and skipped
    /// instead of aborting the others.
    pub fn run_scripts_for_scene(&mut self, active_scene_id: Uuid) -> Result<(), String> {
        // A new frame: scripts draw again (immediate mode)
        self.clear_drawings();
        let result = self.run_updates(active_scene_id);
        // The scene's UI elements, under what scripts drew
        self.draw_ui_elements(active_scene_id);
        self.finish_drawings();
        result
    }

    /// Run the frame's timers, camera and `update` functions (see
    /// [`run_scripts_for_scene`](Self::run_scripts_for_scene)).
    fn run_updates(&mut self, active_scene_id: Uuid) -> Result<(), String> {
        let scene_manager = self
            .scene_manager
            .clone()
            .ok_or_else(|| "Lua session not started".to_string())?;

        // Snapshot the instances without holding a borrow while scripts run:
        // scripts may change the scene through bindings
        let ScriptedEntities { files, instances } = {
            let manager = scene_manager.borrow();
            let scene = manager
                .get_scene(active_scene_id)
                .ok_or_else(|| "Active scene not found.".to_string())?;
            // Forget the state of entities that no longer exist, and the
            // contacts of inactive ones (they have none)
            let exists = |id: &Uuid| scene.entities.contains_key(id);
            self.runner.retain_entities(|id| exists(&id));
            self.previous_contacts.retain(|id, _| {
                scene
                    .entities
                    .get(id)
                    .is_some_and(|entity| scene.is_active(entity))
            });
            self.id_strings
                .retain(|id, _| *id == active_scene_id || exists(id));
            ScriptedEntities::of(scene)
        };
        self.runner.set_scene(active_scene_id);

        // Each file is checked for changes once per frame, after the
        // modules scripts required
        self.runner.refresh_modules();
        let scripts: Vec<(ScriptId, Option<CompiledScript>)> = files
            .iter()
            .map(|path| {
                let id = self.runner.refresh(&self.lua, path);
                (id, self.runner.script(id))
            })
            .collect();
        let scene_arg = self.lua_id(active_scene_id).map_err(|e| e.to_string())?;

        // The global scripts start first: their init, and on_scene_start in
        // a scene that just started, before the scene's scripts
        self.start_global_scripts(active_scene_id)?;
        // Timers and tweens come first, then the camera: updates see where
        // tweens and the camera are (to place a background by the camera)
        self.run_timers(active_scene_id);
        self.move_camera(active_scene_id);

        for (entity_id, file) in instances {
            let (script_id, Some(script)) = &scripts[file] else {
                continue;
            };
            // The entity may have been removed by a script earlier this frame
            if !entity_exists(&scene_manager, active_scene_id, entity_id) {
                continue;
            }
            let key = InstanceKey {
                entity: entity_id,
                script: *script_id,
            };
            if !self
                .runner
                .ensure_initialized(&self.lua, key, active_scene_id, script)
            {
                continue;
            }
            if let Some(update_fn) = &script.update_fn {
                let entity_arg = self.lua_id(entity_id).map_err(|e| e.to_string())?;
                let result = self.runner.hook_in(
                    &self.lua,
                    key,
                    script,
                    update_fn,
                    (&scene_arg, &entity_arg),
                );
                if let Err(e) = result {
                    LOGGER.error(format!(
                        "Script update() error for entity {} ({}): {}",
                        entity_id,
                        files[file].display(),
                        e
                    ));
                }
            }
        }
        // ...and the global scripts' update after the scene's: what they
        // draw is on top
        self.update_global_scripts(active_scene_id)
    }

    /// Run the `fixed_update(scene_id, entity_id)` hook of every script
    /// instance that has one, before a physics step of `step_dt` seconds;
    /// `delta_time` is `step_dt` meanwhile. Called by the runtime before
    /// each step, so these hooks run at the physics' fixed rate (zero to a
    /// few times a frame).
    pub fn run_fixed_update(&mut self, active_scene_id: Uuid, step_dt: f32) -> Result<(), String> {
        if !self
            .runner
            .any_script(|script| script.fixed_update_fn.is_some())
        {
            return Ok(());
        }
        let scene_manager = self
            .scene_manager
            .clone()
            .ok_or_else(|| "Lua session not started".to_string())?;
        let ScriptedEntities { files, instances } = {
            let manager = scene_manager.borrow();
            let Some(scene) = manager.get_scene(active_scene_id) else {
                return Ok(());
            };
            ScriptedEntities::of(scene)
        };
        let scripts: Vec<Option<(ScriptId, CompiledScript)>> = files
            .iter()
            .map(|path| {
                let id = self.runner.id(path);
                let script = self
                    .runner
                    .script(id)
                    .filter(|script| script.fixed_update_fn.is_some());
                script.map(|script| (id, script))
            })
            .collect();
        let globals = self.lua.globals();
        globals
            .set("delta_time", f64::from(step_dt))
            .map_err(|e| e.to_string())?;
        let scene_arg = self.lua_id(active_scene_id).map_err(|e| e.to_string())?;
        for (entity_id, file) in instances {
            let Some((script_id, script)) = &scripts[file] else {
                continue;
            };
            let Some(hook) = &script.fixed_update_fn else {
                continue;
            };
            if !entity_exists(&scene_manager, active_scene_id, entity_id) {
                continue;
            }
            let key = InstanceKey {
                entity: entity_id,
                script: *script_id,
            };
            if !self
                .runner
                .ensure_initialized(&self.lua, key, active_scene_id, script)
            {
                continue;
            }
            let entity_arg = self.lua_id(entity_id).map_err(|e| e.to_string())?;
            let result =
                self.runner
                    .hook_in(&self.lua, key, script, hook, (&scene_arg, &entity_arg));
            if let Err(e) = result {
                LOGGER.error(format!(
                    "Script fixed_update() error for entity {} ({}): {}",
                    entity_id,
                    files[file].display(),
                    e
                ));
            }
        }
        // ...and the global scripts' after the scene's
        let result = self.fixed_update_global_scripts(active_scene_id);
        globals
            .set("delta_time", f64::from(self.frame_dt))
            .map_err(|e| e.to_string())?;
        result
    }

    /// An entity or scene id as a Lua string, cached for the scene.
    fn lua_id(&mut self, id: Uuid) -> mlua::Result<mlua::LuaString> {
        if let Some(string) = self.id_strings.get(&id) {
            return Ok(string.clone());
        }
        let string = self.lua.create_string(id.to_string())?;
        self.id_strings.insert(id, string.clone());
        Ok(string)
    }

    /// Fire `on_collision(scene_id, entity_id, other_id)` for every contact a
    /// scripted entity gained since the last call, and
    /// `on_collision_end(scene_id, entity_id, other_id)` for every contact it
    /// lost, in each of its scripts that has the hook. Called by the runtime
    /// after each physics step.
    pub fn dispatch_collision_events(&mut self, active_scene_id: Uuid) -> Result<(), String> {
        let scene_manager = self
            .scene_manager
            .clone()
            .ok_or_else(|| "Lua session not started".to_string())?;
        let physics = self
            .physics_engine
            .clone()
            .ok_or_else(|| "Lua session not started".to_string())?;

        // Scripts are (re)loaded by the update pass; use what's loaded. Only
        // entities with a script that has a collision hook track contacts.
        let ScriptedEntities { files, instances } = {
            let manager = scene_manager.borrow();
            let Some(scene) = manager.get_scene(active_scene_id) else {
                return Ok(());
            };
            ScriptedEntities::of(scene)
        };
        let scripts: Vec<Option<(ScriptId, CompiledScript)>> = files
            .iter()
            .map(|path| {
                let id = self.runner.id(path);
                let script = self.runner.script(id).filter(|script| {
                    script.on_collision_fn.is_some() || script.on_collision_end_fn.is_some()
                });
                script.map(|script| (id, script))
            })
            .collect();
        // The entities listening, with the files of their listening scripts
        // (an entity's instances are next to each other)
        let mut listening: Vec<(Uuid, Vec<usize>)> = Vec::new();
        for (entity_id, file) in instances {
            if scripts[file].is_none() {
                continue;
            }
            match listening.last_mut() {
                Some((last, files)) if *last == entity_id => files.push(file),
                _ => listening.push((entity_id, vec![file])),
            }
        }
        // Their contacts, read up front
        let contacts: Vec<(Uuid, Vec<usize>, HashSet<Uuid>)> = {
            let physics = physics.borrow();
            listening
                .into_iter()
                .map(|(id, files)| {
                    let current = physics.get_colliding_entities(id).into_iter().collect();
                    (id, files, current)
                })
                .collect()
        };

        for (entity_id, entity_files, current) in contacts {
            let previous = self
                .previous_contacts
                .remove(&entity_id)
                .unwrap_or_default();
            let started: Vec<Uuid> = current.difference(&previous).copied().collect();
            let ended: Vec<Uuid> = previous.difference(&current).copied().collect();
            self.previous_contacts.insert(entity_id, current);
            if started.is_empty() && ended.is_empty() {
                continue;
            }
            // Contacts that ended first, so leaving one zone comes before
            // entering the next
            for (others, hook_name) in [(ended, "on_collision_end"), (started, "on_collision")] {
                for other_id in others {
                    for &file in &entity_files {
                        let Some((script_id, script)) = &scripts[file] else {
                            continue;
                        };
                        let hook = match hook_name {
                            "on_collision" => &script.on_collision_fn,
                            _ => &script.on_collision_end_fn,
                        };
                        let Some(hook) = hook else {
                            continue;
                        };
                        // An earlier handler may have removed an entity. A
                        // contact that started needs both; one that ended is
                        // reported even when the other entity is gone.
                        let other_needed = hook_name == "on_collision";
                        if !entity_exists(&scene_manager, active_scene_id, entity_id)
                            || (other_needed
                                && !entity_exists(&scene_manager, active_scene_id, other_id))
                        {
                            continue;
                        }
                        let key = InstanceKey {
                            entity: entity_id,
                            script: *script_id,
                        };
                        // Hooks always see an initialized instance
                        if !self
                            .runner
                            .ensure_initialized(&self.lua, key, active_scene_id, script)
                        {
                            continue;
                        }
                        let args = self.lua_id(active_scene_id).and_then(|scene| {
                            let entity = self.lua_id(entity_id)?;
                            Ok((scene, entity, self.lua_id(other_id)?))
                        });
                        let result = args.and_then(|(scene, entity, other)| {
                            self.runner.hook_in(
                                &self.lua,
                                key,
                                script,
                                hook,
                                (&scene, &entity, &other),
                            )
                        });
                        if let Err(e) = result {
                            LOGGER.error(format!(
                                "Script {}() error for entity {} ({}): {}",
                                hook_name,
                                entity_id,
                                files[file].display(),
                                e
                            ));
                        }
                    }
                }
            }
        }

        Ok(())
    }
}

/// A time scale from 0 to [`MAX_TIME_SCALE`].
fn check_time_scale(scale: f32) -> Result<f32, String> {
    if (0.0..=MAX_TIME_SCALE).contains(&scale) {
        Ok(scale)
    } else {
        Err(format!(
            "the time scale goes from 0 to {}, not {}",
            MAX_TIME_SCALE, scale
        ))
    }
}

fn entity_exists(scene_manager: &RefCell<SceneManager>, scene_id: Uuid, entity_id: Uuid) -> bool {
    scene_manager
        .borrow()
        .get_scene(scene_id)
        .is_some_and(|scene| scene.entities.contains_key(&entity_id))
}

//! Play mode: the state machine and the per-frame game loop tying scenes,
//! scripts, physics, audio and rendering together.
//!
//! [`GameRuntime::update`] is what the editor and the standalone player call
//! every frame. It is [`tick`](GameRuntime::tick) (simulation, headless and
//! testable) followed by [`paint`](GameRuntime::paint).

use crate::{
    audio::AudioEngine,
    input::{GamepadBackend, GamepadButton, GamepadEvent, InputAccess, InputActions, InputHandler},
    logger::LOGGER,
    physics::{Driver, PhysicsEngine},
    render::{Camera, GameView, RenderEngine, Transition},
    save::SaveData,
    scene::{AttributeValue, Scene, SceneManager},
    scripting::{BreakpointHit, LuaScripting},
};
use egui::Rect;
use std::cell::{Ref, RefCell, RefMut};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Instant;
use uuid::Uuid;

mod profile;

pub use profile::{FrameTimes, PROFILE_FRAMES, Profile};

/// At most this many fixed physics steps run per rendered frame; slower
/// frames make the whole game (scripts included) run in slow motion instead
/// of spiraling into ever longer catch-up work.
const MAX_STEPS_PER_FRAME: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeState {
    Playing,
    Paused,
    /// A script ended the game (e.g. player death). The final frame stays
    /// on screen; the only way out is a reset.
    Ended,
    Stopped,
}

/// Which view of the world [`GameRuntime::paint`] draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CameraMode {
    /// The scene's default camera entity, scaled to fit the viewport and
    /// letterboxed. Used by exported games.
    Game,
    /// A camera controlled by the caller (the editor's pan and zoom).
    Free { position: (f32, f32), zoom: f32 },
}

/// A scene transition under way (see [`GameRuntime::change_scene_with`]).
#[derive(Clone, Copy, Debug)]
struct ActiveTransition {
    transition: Transition,
    /// The scene it goes to
    target: Uuid,
    /// Seconds since it started
    elapsed: f32,
    /// The scene changed already: the new one is showing
    switched: bool,
}

/// Owns the play-mode state of the engine.
///
/// The scene manager, physics engine, input handler and audio engine are
/// shared via `Rc<RefCell<...>>` because Lua script bindings hold handles to
/// them; see `LuaScripting::start_session`.
pub struct GameRuntime {
    scene_manager: Rc<RefCell<SceneManager>>,
    /// The scenes as they were when `run` started, restored by `reset`
    initial_state: Option<SceneManager>,
    physics_engine: Rc<RefCell<PhysicsEngine>>,
    render_engine: RenderEngine,
    input_handler: Rc<RefCell<InputHandler>>,
    audio_engine: Rc<RefCell<AudioEngine>>,
    // What scripts save between runs; shared with the scripting session
    save_data: Rc<RefCell<SaveData>>,
    state: RuntimeState,
    lua_scripting: LuaScripting,
    camera_mode: CameraMode,
    // Draw physics collider outlines over the game (a debugging aid)
    show_colliders: bool,
    // Invalid animations already reported this session
    reported_animation_problems: HashSet<String>,
    // The keyframe clips entities play, read from their files
    clips: crate::animation::ClipLibrary,
    // The animators (state machines) entities play, and their states
    animators: crate::animation::Animators,
    // How long the last frames' parts took
    profile: Profile,
    // The frame being timed
    timing: FrameTimes,
    // Scripts' calls are timed per file (see set_script_profiling)
    script_profiling: bool,
    // The breakpoint the game paused at, if it did
    breakpoint: Option<BreakpointHit>,
    // Play one frame, then pause (see step)
    stepping: bool,
    // Fixed-timestep accumulator: real time not yet consumed by physics steps
    time_accumulator: f32,
    // Gamepad events for the next frame (see queue_gamepad_events)
    queued_gamepad_events: Vec<GamepadEvent>,
    // Read the system's gamepads (see set_gamepads)...
    use_gamepads: bool,
    // ...through this, once opened (None until then, or if that failed)
    gamepads: Option<GamepadBackend>,
    gamepads_opened: bool,
    // A pointer button pressed on the game is still down (see update)
    pointer_held_by_game: bool,
    // The scene transition under way, if any (see change_scene_with)
    transition: Option<ActiveTransition>,
    // The project's input actions (see set_input_actions), which every run
    // starts from
    input_actions: InputActions,
    // The game has the window to itself (see set_owns_window)
    owns_window: bool,
}

impl GameRuntime {
    /// `target_fps` is the fixed simulation rate; rendering runs at the
    /// display refresh rate and physics catches up in fixed steps.
    pub fn new(
        scene_manager: SceneManager,
        mut physics_engine: PhysicsEngine,
        render_engine: RenderEngine,
        input_handler: InputHandler,
        audio_engine: AudioEngine,
        target_fps: u32,
    ) -> Self {
        physics_engine.set_time_step(1.0 / target_fps.max(1) as f32);
        let save_data = Rc::new(RefCell::new(SaveData::in_memory()));
        let mut lua_scripting = LuaScripting::new();
        lua_scripting.set_save_data(Rc::clone(&save_data));

        Self {
            scene_manager: Rc::new(RefCell::new(scene_manager)),
            initial_state: None,
            physics_engine: Rc::new(RefCell::new(physics_engine)),
            render_engine,
            input_handler: Rc::new(RefCell::new(input_handler)),
            audio_engine: Rc::new(RefCell::new(audio_engine)),
            save_data,
            state: RuntimeState::Stopped,
            lua_scripting,
            camera_mode: CameraMode::Game,
            show_colliders: false,
            reported_animation_problems: HashSet::new(),
            clips: crate::animation::ClipLibrary::default(),
            animators: crate::animation::Animators::default(),
            profile: Profile::default(),
            timing: FrameTimes::default(),
            script_profiling: false,
            breakpoint: None,
            stepping: false,
            time_accumulator: 0.0,
            queued_gamepad_events: Vec::new(),
            use_gamepads: false,
            gamepads: None,
            gamepads_opened: false,
            pointer_held_by_game: false,
            input_actions: InputActions::new(),
            transition: None,
            owns_window: false,
        }
    }

    pub fn get_state(&self) -> RuntimeState {
        self.state
    }

    pub fn is_playing(&self) -> bool {
        self.state == RuntimeState::Playing
    }

    pub fn is_paused(&self) -> bool {
        self.state == RuntimeState::Paused
    }

    /// Start playing the active scene (the first scene if none is active):
    /// fresh physics world, fresh Lua session. Starting while not
    /// [`Stopped`](RuntimeState::Stopped) resets first.
    pub fn run(&mut self) -> Result<(), String> {
        if self.state != RuntimeState::Stopped {
            self.reset();
        }

        {
            let mut manager = self.scene_manager.borrow_mut();
            let Some(first_scene) = manager.list_scene().first().map(|(id, _)| *id) else {
                return Err("Cannot run: No scenes in project. Create a scene first.".to_string());
            };
            if manager.get_active_scene().is_none() {
                manager.set_active_scene(first_scene)?;
            }
            self.initial_state = Some(manager.clone());
        }

        // Load the scene into a fresh physics world. Image files are read
        // again, as they may have changed since the last run
        crate::scene::forget_image_sizes();
        crate::render::atlas::forget_atlases();
        {
            let mut physics = self.physics_engine.borrow_mut();
            physics.cleanup();
            if let Some(scene) = self.scene_manager.borrow().get_active_scene() {
                physics.load_scene(scene);
            }
        }

        if let Err(e) = self.lua_scripting.start_session(
            Rc::clone(&self.scene_manager),
            Rc::clone(&self.physics_engine),
            Rc::clone(&self.input_handler),
            Rc::clone(&self.audio_engine),
        ) {
            self.reset();
            return Err(format!("Failed to start Lua session: {}", e));
        }

        LOGGER.info("Game starting with active scene");
        // Bindings scripts changed in an earlier run are forgotten
        self.input_handler
            .borrow_mut()
            .set_actions(self.input_actions.clone());
        self.time_accumulator = 0.0;
        self.reported_animation_problems.clear();
        // Clip and animator files are read again: they may have changed
        // since; entities start in their animators' start states
        self.clips.clear();
        self.animators.clear();
        self.profile = Profile::default();
        self.breakpoint = None;
        self.stepping = false;
        self.state = RuntimeState::Playing;
        Ok(())
    }

    /// Freeze the simulation (and audio); the scene keeps rendering.
    pub fn pause(&mut self) {
        if self.state == RuntimeState::Playing {
            self.audio_engine.borrow_mut().pause_all();
            self.state = RuntimeState::Paused;
        }
    }

    /// Continue a paused game where it left off.
    pub fn resume(&mut self) {
        if self.state == RuntimeState::Paused {
            self.audio_engine.borrow_mut().resume_all();
            self.state = RuntimeState::Playing;
            self.breakpoint = None;
        }
    }

    /// Play one frame of a paused game, then pause again.
    pub fn step(&mut self) {
        if self.state == RuntimeState::Paused {
            self.stepping = true;
            self.resume();
        }
    }

    /// How long the last frames' parts took (see [`Profile`]).
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Time scripts' calls per file each frame ([`Profile::scripts`]), or
    /// stop: it costs a little in every call into a script.
    pub fn set_script_profiling(&mut self, on: bool) {
        self.script_profiling = on;
        self.lua_scripting.set_script_profiling(on);
        if !on {
            self.profile.scripts.clear();
        }
    }

    /// Stop at these lines of these script files: the game pauses after a
    /// frame whose scripts reached one, and [`breakpoint`](Self::breakpoint)
    /// tells where (see [`LuaScripting::set_breakpoints`]).
    pub fn set_breakpoints(&mut self, lines: &[(std::path::PathBuf, usize)]) {
        if let Err(error) = self.lua_scripting.set_breakpoints(lines) {
            LOGGER.error(format!("Breakpoints not set: {}", error));
        }
    }

    /// The breakpoint the game paused at, until it resumes.
    pub fn breakpoint(&self) -> Option<&BreakpointHit> {
        self.breakpoint.as_ref()
    }

    /// Set an attribute of an entity of the game's active scene while it
    /// runs (made when the entity hasn't it); a body follows a new `x` or
    /// `y`.
    pub fn set_entity_attribute(
        &mut self,
        entity: Uuid,
        name: &str,
        value: AttributeValue,
    ) -> Result<(), String> {
        let mut manager = self.scene_manager.borrow_mut();
        let scene = manager
            .get_active_scene_mut()
            .ok_or_else(|| "no active scene".to_string())?;
        scene
            .get_entity_mut(entity)?
            .set_or_create_attribute(name, value)?;
        if matches!(name, "x" | "y")
            && let Some(world) = scene.world_transform(entity)
        {
            self.physics_engine
                .borrow_mut()
                .set_position(entity, world.x, world.y);
        }
        Ok(())
    }

    /// Stop the game and restore the scenes to how they were when it
    /// started.
    pub fn reset(&mut self) {
        self.state = RuntimeState::Stopped;
        self.time_accumulator = 0.0;
        self.transition = None;
        self.physics_engine.borrow_mut().cleanup();
        self.render_engine.clear_cache();
        self.render_engine.clear_particles();
        self.render_engine.reset_tile_animations();
        self.audio_engine.borrow_mut().cleanup();
        if let Some(initial) = self.initial_state.take() {
            *self.scene_manager.borrow_mut() = initial;
        }
    }

    /// Reset and start again, e.g. after game over.
    pub fn restart(&mut self) -> Result<(), String> {
        self.reset();
        self.run()
    }

    /// One rendered frame: feed input, advance the game by the frame's real
    /// duration, and paint it (unless stopped).
    ///
    /// The game gets the keyboard unless another egui widget has keyboard
    /// focus (an editor text field, say), and mouse buttons and scrolling
    /// only while the pointer is over the game itself, not over widgets
    /// drawn on top of it; then gamepads (see
    /// [`set_gamepads`](Self::set_gamepads)). Scripts see the pointer in
    /// game coordinates, through the camera that paints this frame.
    pub fn update(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, viewport_rect: Rect) {
        // measure_text lays text out with this frame's fonts
        self.lua_scripting.set_egui_context(ctx);
        // Click-only, so it can't take keyboard focus; widgets added later
        // in the frame (like the editor's play buttons) are on top of it
        let surface = ui.interact(
            viewport_rect,
            ui.make_persistent_id("game_surface"),
            egui::Sense::CLICK,
        );
        // A press that started on the game stays the game's until it's
        // released, wherever the pointer goes: egui lets go of a click-only
        // widget once the pointer moves a few points
        let pressed_on_game = surface.is_pointer_button_down_on();
        let held = self.pointer_held_by_game;
        self.pointer_held_by_game =
            pressed_on_game || (held && ctx.input(|input| input.pointer.any_down()));
        let access = InputAccess {
            keyboard: !ctx.egui_wants_keyboard_input(),
            pointer: surface.hovered() || pressed_on_game || held,
        };
        ctx.input(|input| {
            self.input_handler
                .borrow_mut()
                .handle_input_with(input, access)
        });
        let mut gamepad_events = std::mem::take(&mut self.queued_gamepad_events);
        if self.use_gamepads && !self.gamepads_opened {
            self.gamepads_opened = true;
            self.gamepads = GamepadBackend::open();
        }
        if let Some(gamepads) = &mut self.gamepads {
            gamepad_events.extend(gamepads.poll());
        }
        self.input_handler
            .borrow_mut()
            .handle_gamepad_events(gamepad_events);
        self.update_game_pointer(viewport_rect);

        let frame_dt = ctx.input(|i| i.stable_dt);
        self.tick(frame_dt);
        if self.state != RuntimeState::Stopped {
            self.paint(ui, viewport_rect);
        }
        // What scripts asked of the window, and the cursor over the game
        self.lua_scripting
            .apply_window(ctx, viewport_rect, self.owns_window);
        if self.state != RuntimeState::Stopped
            && access.pointer
            && let Some(cursor) = self.lua_scripting.game_cursor()
        {
            ctx.set_cursor_icon(cursor);
        }
        ctx.request_repaint();
    }

    /// Advance the game by one rendered frame of `frame_dt` seconds: scripts
    /// run once, then physics catches up in fixed steps, each followed by
    /// the collision hooks of contacts it started or ended, and animations
    /// and particles move on. Does nothing unless playing.
    ///
    /// When a script calls `end_game()` or `change_scene()`, the request
    /// takes effect as soon as the current pass of hooks (the scripts'
    /// updates, or one step's collision hooks) finishes, and the rest of the
    /// frame is skipped.
    pub fn tick(&mut self, frame_dt: f32) {
        if self.state != RuntimeState::Playing {
            return;
        }
        let started = Instant::now();
        self.timing = FrameTimes::default();
        self.run_frame(frame_dt);
        self.timing.tick = started.elapsed();
        self.profile.push(self.timing);
        if self.script_profiling {
            self.profile.scripts = self.lua_scripting.take_script_times();
        }
        if let Some(hit) = self.lua_scripting.take_breakpoint_hit() {
            LOGGER.info(format!(
                "Breakpoint at {}:{}: the game paused",
                hit.file.display(),
                hit.line
            ));
            self.pause();
            self.breakpoint = Some(hit);
        }
        if std::mem::take(&mut self.stepping) {
            self.pause();
        }
    }

    /// One frame of the playing game (see [`tick`](Self::tick)).
    fn run_frame(&mut self, frame_dt: f32) {
        let step_dt = self.physics_engine.borrow().get_time_step();
        let longest = step_dt * MAX_STEPS_PER_FRAME as f32;
        // Scripts and physics see the same (clamped) time: real time, and
        // game time, which goes by as fast as scripts' time scale says
        let real_dt = frame_dt.clamp(0.0, longest);
        let frame_dt = (real_dt * self.lua_scripting.time_scale()).min(longest);
        // A transition may change the scene before this frame plays. It
        // goes by in real time, so a paused game can change scenes.
        self.advance_transition(real_dt);
        let Some(scene_id) = self.scene_manager.borrow().active_scene else {
            LOGGER.error("The active scene is gone; stopping the game");
            self.reset();
            return;
        };
        // Sounds scripts play this frame are placed for the camera as it is
        self.place_sounds(scene_id);
        self.physics_engine.borrow_mut().begin_frame(frame_dt);

        let scripts_started = Instant::now();
        if let Err(e) = self.lua_scripting.update_time(frame_dt, real_dt) {
            LOGGER.error(format!("Failed to update Lua time: {}", e));
        }
        // The focus moves first: a text field that has it keeps the keys
        // from the game's key checks and actions
        self.lua_scripting
            .update_button_focus(&self.input_handler.borrow());
        if self.lua_scripting.text_field_has_keyboard() {
            self.input_handler.borrow_mut().withhold_keyboard();
        }
        // Esc and gamepad B close an open dropdown's list, and only that
        if self
            .lua_scripting
            .popup_takes_back_press(&self.input_handler.borrow())
        {
            let mut input = self.input_handler.borrow_mut();
            input.withhold_key(egui::Key::Escape);
            input.withhold_gamepad_button(GamepadButton::East);
        }
        self.input_handler.borrow_mut().update_actions();
        if let Err(e) = self
            .lua_scripting
            .bind_keys_pressed(&self.input_handler.borrow())
        {
            LOGGER.error(format!("Failed to update Lua keys_pressed: {}", e));
        }
        if let Err(e) = self.lua_scripting.run_scripts_for_scene(scene_id) {
            LOGGER.error(format!(
                "Error running scripts for scene {}: {}",
                scene_id, e
            ));
        }
        self.timing.scripts = scripts_started.elapsed();
        if self.end_if_requested() || self.switch_if_requested() {
            return;
        }

        self.time_accumulator += frame_dt;
        while self.time_accumulator >= step_dt {
            self.time_accumulator -= step_dt;
            let fixed_started = Instant::now();
            if let Err(e) = self.lua_scripting.run_fixed_update(scene_id, step_dt) {
                LOGGER.error(format!("Error running fixed_update hooks: {}", e));
            }
            self.timing.fixed_scripts += fixed_started.elapsed();
            if self.end_if_requested() || self.switch_if_requested() {
                return;
            }
            let physics_started = Instant::now();
            {
                let mut manager = self.scene_manager.borrow_mut();
                let Some(scene) = manager.get_scene_mut(scene_id) else {
                    break;
                };
                self.physics_engine.borrow_mut().step(scene);
            }
            self.timing.physics += physics_started.elapsed();
            let collisions_started = Instant::now();
            if let Err(e) = self.lua_scripting.dispatch_collision_events(scene_id) {
                LOGGER.error(format!("Error dispatching collision events: {}", e));
            }
            self.timing.fixed_scripts += collisions_started.elapsed();
            if self.end_if_requested() || self.switch_if_requested() {
                return;
            }
        }

        // Clips, sprite sheet animations, particles and animated tiles move
        // on by the frame's time
        let animation_started = Instant::now();
        let mut clip_events = Vec::new();
        {
            let mut manager = self.scene_manager.borrow_mut();
            if let Some(scene) = manager.get_scene_mut(scene_id) {
                // Animators choose their entities' states (the clips they
                // play), and the clips play
                let clips = self.animators.advance(
                    scene,
                    frame_dt,
                    &mut self.clips,
                    crate::project::ProjectManager::resolve_asset_path,
                );
                // Bodies go where the clips put their entities, kinematic
                // ones moving on as fast as the clips move them
                let mut physics = self.physics_engine.borrow_mut();
                let mut driven = clips.velocities;
                for id in clips.moved {
                    if !driven.iter().any(|(driven, _)| *driven == id) {
                        driven.push((id, [None, None]));
                    }
                }
                for (id, velocity) in driven {
                    if let Some(world) = scene.world_transform(id) {
                        physics.drive(Driver::Clips, id, (world.x, world.y), velocity);
                    }
                }
                physics.end_drive(Driver::Clips);
                drop(physics);
                clip_events = clips.events;
                for problem in clips
                    .problems
                    .into_iter()
                    .chain(crate::render::advance_animations(scene, frame_dt))
                {
                    if self.reported_animation_problems.insert(problem.clone()) {
                        LOGGER.warning(problem);
                    }
                }
                let bursts = self.lua_scripting.take_particle_bursts();
                self.render_engine
                    .update_particles(scene, frame_dt, |_| true, bursts);
                self.render_engine.advance_tile_animations(frame_dt);
            }
        }
        if !clip_events.is_empty() {
            self.lua_scripting
                .dispatch_animation_events(scene_id, &clip_events);
        }
        self.timing.animation = animation_started.elapsed();
        if !clip_events.is_empty() && (self.end_if_requested() || self.switch_if_requested()) {
            return;
        }

        self.place_sounds(scene_id);
        self.audio_engine.borrow_mut().update();
    }

    /// Hear placed sounds from the middle of the scene's camera frame, and
    /// move those following entities to the entities' middles (see
    /// [`AudioEngine::move_followers`]).
    fn place_sounds(&self, scene_id: Uuid) {
        let manager = self.scene_manager.borrow();
        let scene = manager.get_scene(scene_id);
        let listener =
            scene
                .and_then(crate::render::camera_frame)
                .map(|frame| crate::audio::Listener {
                    position: (
                        frame.world_min.0 + frame.world_size.0 / 2.0,
                        frame.world_min.1 + frame.world_size.1 / 2.0,
                    ),
                    width: frame.world_size.0,
                });
        let mut audio = self.audio_engine.borrow_mut();
        audio.set_listener(listener);
        audio.move_followers(|entity| {
            let scene = scene?;
            Some(scene.world_middle(scene.get_entity(entity).ok()?))
        });
    }

    /// Stop the game if a script called `quit()` (an exported game's window
    /// then closes, see [`set_owns_window`](Self::set_owns_window)), or
    /// switch to [`Ended`](RuntimeState::Ended) if one called `end_game()`.
    fn end_if_requested(&mut self) -> bool {
        if self.lua_scripting.quit_requested() {
            LOGGER.info("A script called quit(): the game stopped");
            self.reset();
            return true;
        }
        if !self.lua_scripting.take_game_stop_request() {
            return false;
        }
        LOGGER.info("Game over: a script called end_game()");
        self.audio_engine.borrow_mut().stop_all();
        self.state = RuntimeState::Ended;
        true
    }

    /// Switch scenes if a script called `change_scene()`, or start the
    /// transition it asked for. Returns whether the scene changed.
    fn switch_if_requested(&mut self) -> bool {
        let Some(change) = self.lua_scripting.take_scene_change_request() else {
            return false;
        };
        if let Some(transition) = change.transition {
            self.start_transition(change.scene, transition);
            return false;
        }
        match self.switch_scene(change.scene) {
            Ok(()) => true,
            Err(e) => {
                LOGGER.error(format!("change_scene failed: {}", e));
                false
            }
        }
    }

    /// Go to another scene through a transition (what `change_scene` does
    /// with options): the transition's color covers the frame over the
    /// first half of its time, the scene changes as
    /// [`switch_scene`](Self::switch_scene) does, and the new scene shows
    /// over the second half. Both scenes play meanwhile. While the frame is
    /// still being covered, other changes are ignored; once the new scene
    /// shows, another one covers it again from where it is.
    ///
    /// Fails when no game is running or the scene doesn't exist.
    pub fn change_scene_with(
        &mut self,
        scene_id: Uuid,
        transition: Transition,
    ) -> Result<(), String> {
        if self.state == RuntimeState::Stopped {
            return Err("no game is running".to_string());
        }
        if self.scene_manager.borrow().get_scene(scene_id).is_none() {
            return Err(format!("scene {} not found", scene_id));
        }
        self.start_transition(scene_id, transition);
        Ok(())
    }

    fn start_transition(&mut self, target: Uuid, transition: Transition) {
        let elapsed = match self.transition {
            // Covering: the first change stands
            Some(active) if !active.switched => return,
            // Uncovering: cover again from where it is
            Some(active) => transition.elapsed_at(active.transition.coverage(active.elapsed)),
            None => 0.0,
        };
        self.transition = Some(ActiveTransition {
            transition,
            target,
            elapsed,
            switched: false,
        });
    }

    /// How much of the frame a scene transition covers now, from 0 (none
    /// under way) to 1.
    pub fn transition_coverage(&self) -> f32 {
        self.transition
            .map_or(0.0, |active| active.transition.coverage(active.elapsed))
    }

    /// Move the transition under way on by `frame_dt`, changing the scene
    /// at its midpoint.
    fn advance_transition(&mut self, frame_dt: f32) {
        let Some(mut active) = self.transition else {
            return;
        };
        active.elapsed += frame_dt;
        if !active.switched && active.elapsed >= active.transition.midpoint() {
            active.switched = true;
            if let Err(e) = self.load_scene(active.target) {
                LOGGER.error(format!("change_scene failed: {}", e));
                self.transition = None;
                return;
            }
        }
        self.transition = (active.elapsed < active.transition.seconds).then_some(active);
    }

    /// Make another scene the active one while the game runs (what the
    /// `change_scene` script binding does). The scene starts over as it was
    /// when the game started, so switching to the current scene restarts
    /// it: a new physics world (keeping the current gravity) is built from
    /// it, and its scripted entities run `init` again. The scripting session
    /// (`script_state`, loaded scripts) and playing sounds carry over.
    ///
    /// A scene transition under way is called off.
    ///
    /// Fails when no game is running or the scene doesn't exist.
    pub fn switch_scene(&mut self, scene_id: Uuid) -> Result<(), String> {
        self.load_scene(scene_id)?;
        self.transition = None;
        Ok(())
    }

    /// Make a scene the active one, starting over (see
    /// [`switch_scene`](Self::switch_scene)).
    fn load_scene(&mut self, scene_id: Uuid) -> Result<(), String> {
        if self.state == RuntimeState::Stopped {
            return Err("no game is running".to_string());
        }
        let name = {
            let mut manager = self.scene_manager.borrow_mut();
            let Some(scene) = manager.get_scene(scene_id) else {
                return Err(format!("scene {} not found", scene_id));
            };
            let name = scene.name.clone();
            if let Some(fresh) = self
                .initial_state
                .as_ref()
                .and_then(|initial| initial.get_scene(scene_id))
            {
                manager.scenes.insert(scene_id, fresh.clone());
            }
            manager.set_active_scene(scene_id)?;
            name
        };

        {
            let mut physics = self.physics_engine.borrow_mut();
            let (gravity_x, gravity_y) = physics.get_gravity();
            physics.cleanup();
            physics.set_gravity(gravity_x, gravity_y);
            if let Some(scene) = self.scene_manager.borrow().get_scene(scene_id) {
                physics.load_scene(scene);
            }
        }
        self.lua_scripting.begin_scene();
        self.render_engine.clear_particles();
        self.time_accumulator = 0.0;
        LOGGER.info(format!("Switched to scene '{}'", name));
        Ok(())
    }

    /// How the active scene appears in a viewport of `viewport_size`: the
    /// render camera and the viewport-relative frame it fills (smaller than
    /// the viewport when letterboxed). `None` when the game camera can't be
    /// used.
    fn view(&self, scene: &Scene, viewport_size: (f32, f32)) -> Option<GameView> {
        match self.camera_mode {
            CameraMode::Free { position, zoom } => Some(GameView {
                camera: Camera { position, zoom },
                frame: (0.0, 0.0, viewport_size.0, viewport_size.1),
            }),
            CameraMode::Game => crate::render::game_view(scene, viewport_size),
        }
    }

    /// Record where the pointer is in the game: in world coordinates
    /// through this frame's camera, and in the camera frame's pixels.
    fn update_game_pointer(&mut self, viewport_rect: Rect) {
        let manager = self.scene_manager.borrow();
        let Some(scene) = manager.get_active_scene() else {
            return;
        };
        let Some(view) = self.view(scene, (viewport_rect.width(), viewport_rect.height())) else {
            return;
        };
        let mut input = self.input_handler.borrow_mut();
        let frame = crate::render::camera_frame(scene);
        let in_frame = |local: egui::Vec2| {
            let world = view.camera.screen_to_world((local.x, local.y));
            (
                world,
                frame.map_or(world, |frame| frame.world_to_pixels(world)),
            )
        };
        let local = input.get_mouse_pos() - viewport_rect.min;
        let (world, screen) = in_frame(local);
        input.set_game_pointer(world, screen);
        // The wheel's scroll measured the same way
        let scroll = input.get_scroll_delta().map_or((0.0, 0.0), |delta| {
            let (_, scrolled) = in_frame(local + delta);
            (scrolled.0 - screen.0, scrolled.1 - screen.1)
        });
        input.set_game_scroll(scroll);
    }

    /// Paint the active scene into `viewport_rect`, through the current
    /// [`CameraMode`]: sprites, what scripts drew in the world this frame,
    /// then what they drew over the game (text, rectangles, lines,
    /// circles, images, buttons), then collider outlines when enabled with
    /// [`set_show_colliders`](Self::set_show_colliders).
    pub fn paint(&mut self, ui: &mut egui::Ui, viewport_rect: Rect) {
        let started = Instant::now();
        self.paint_frame(ui, viewport_rect);
        if let Some(frame) = self.profile.frames.back_mut() {
            frame.paint = started.elapsed();
        }
    }

    /// Paint the game (see [`paint`](Self::paint)).
    fn paint_frame(&mut self, ui: &mut egui::Ui, viewport_rect: Rect) {
        let manager = self.scene_manager.borrow();
        let Some(scene) = manager.get_active_scene() else {
            return;
        };

        let mut clip_rect = viewport_rect;
        if let Some(view) = self.view(scene, (viewport_rect.width(), viewport_rect.height())) {
            self.render_engine.camera = view.camera;
            let (x, y, w, h) = view.frame;
            clip_rect = Rect::from_min_size(viewport_rect.min + egui::vec2(x, y), egui::vec2(w, h));
            if self.camera_mode == CameraMode::Game {
                // Letterbox bars around the camera frame
                ui.painter()
                    .rect_filled(viewport_rect, 0.0, egui::Color32::BLACK);
            }
        }

        self.render_engine
            .update_viewport_size(viewport_rect.width(), viewport_rect.height());
        // Parallax layers are where they're placed while the camera is where
        // the scene placed it
        let placed = self
            .initial_state
            .as_ref()
            .and_then(|initial| initial.get_scene(scene.id))
            .and_then(crate::render::camera_frame);
        self.render_engine
            .set_parallax_origin(placed.map(|frame| frame.world_min));
        let render_queue = self.render_engine.render(scene);
        let effects = self.render_engine.scene_effects(scene, &render_queue);
        let frame = crate::render::camera_frame(scene);
        drop(manager);

        // Clip all game drawing to the visible area; the GPU scissor also
        // handles rotated sprites correctly
        let painter = ui.painter().with_clip_rect(clip_rect);
        let ctx = ui.ctx().clone();
        let camera = self.render_engine.camera;
        // Screen points per camera frame pixel
        let frame_scale = frame.map_or(camera.zoom, |frame| {
            camera.zoom * frame.world_size.0 / frame.size.0.max(f32::MIN_POSITIVE)
        });
        let time = self.render_engine.clock();
        self.render_engine.paint_scene(
            &painter,
            &crate::render::SceneDraw {
                queue: &render_queue,
                origin: viewport_rect.min,
                clip: clip_rect,
                effects: &effects,
                frame_scale,
                time,
            },
        );

        // What scripts drew in the world, over the sprites, moving and
        // zooming with them: world units map to the screen like sprites'
        let fonts = self.lua_scripting.fonts();
        let world = self.lua_scripting.world_drawings();
        if !world.is_empty() {
            let camera = self.render_engine.camera;
            let origin = camera.world_to_screen((0.0, 0.0));
            let render_engine = &mut self.render_engine;
            crate::render::paint_hud(
                &painter,
                &world,
                viewport_rect.min + egui::vec2(origin.0, origin.1),
                camera.zoom,
                |path| render_engine.image_texture(&ctx, path),
                |path| fonts.borrow_mut().family(&ctx, path),
            );
        }
        drop(world);

        // The camera frame on screen, wherever it is: what scripts drew is
        // laid out in its pixels and scales with it, and transitions cover it
        let camera = self.render_engine.camera;
        let frame_on_screen = frame.map(|frame| {
            let min = camera.world_to_screen(frame.world_min);
            let origin = viewport_rect.min + egui::vec2(min.0, min.1);
            let scale = camera.zoom * frame.world_size.0 / frame.size.0;
            let rect = Rect::from_min_size(
                origin,
                egui::vec2(frame.size.0 * scale, frame.size.1 * scale),
            );
            (rect, scale)
        });
        let hud = self.lua_scripting.hud();
        if !hud.is_empty()
            && let Some((frame_rect, scale)) = frame_on_screen
        {
            let hud_painter = ui.painter().with_clip_rect(frame_rect.intersect(clip_rect));
            let render_engine = &mut self.render_engine;
            crate::render::paint_hud(
                &hud_painter,
                &hud,
                frame_rect.min,
                scale,
                |path| render_engine.image_texture(&ctx, path),
                |path| fonts.borrow_mut().family(&ctx, path),
            );
        }
        drop(hud);

        if let (Some(active), Some((frame_rect, _))) = (self.transition, frame_on_screen) {
            let painter = ui.painter().with_clip_rect(frame_rect.intersect(clip_rect));
            active
                .transition
                .paint(&painter, frame_rect, active.elapsed);
        }

        if self.show_colliders {
            let physics = self.physics_engine.borrow();
            let outlines = physics.collider_outlines();
            for outline in self.render_engine.render_colliders(&outlines) {
                crate::render::paint_collider_outline(&painter, &outline, viewport_rect.min);
            }
            let camera = self.render_engine.camera;
            for joint in physics.joint_outlines() {
                let ends = joint.ends.map(|end| {
                    let (x, y) = camera.world_to_screen(end);
                    viewport_rect.min + egui::vec2(x, y)
                });
                crate::render::paint_joint_outline(&painter, joint.kind, ends);
            }
        }
    }

    pub fn set_camera_mode(&mut self, mode: CameraMode) {
        self.camera_mode = mode;
    }

    /// Draw with the GPU renderer into egui's wgpu target, or with egui's
    /// painter (`None`, the default); see [`RenderEngine::set_gpu`].
    pub fn set_gpu(&mut self, target: Option<crate::render::GpuTarget>) {
        self.render_engine.set_gpu(target);
    }

    /// Draw the game's images for pixel art (see
    /// [`RenderEngine::set_pixel_art`]).
    pub fn set_pixel_art(&mut self, pixel_art: bool) {
        self.render_engine.set_pixel_art(pixel_art);
    }

    /// Draw physics collider outlines over the game, for debugging. Off by
    /// default, so exported games never show them.
    pub fn set_show_colliders(&mut self, show: bool) {
        self.show_colliders = show;
    }

    /// Replace the scenes, e.g. with the editor's current state before
    /// playing. Takes effect at the next [`run`](Self::run).
    pub fn set_scene_manager(&mut self, scene_manager: SceneManager) {
        *self.scene_manager.borrow_mut() = scene_manager;
    }

    pub fn get_scene_manager(&self) -> Ref<'_, SceneManager> {
        self.scene_manager.borrow()
    }

    /// Whether the game has the window to itself, as exported games do:
    /// then [`update`](Self::update) applies what scripts ask of it
    /// (`set_fullscreen`, `set_window_size`), and closes it after `quit()`.
    /// Otherwise (the editor, by default) `quit()` only stops the game, and
    /// the requests are only what `is_fullscreen` and `get_window_size`
    /// say.
    pub fn set_owns_window(&mut self, owns: bool) {
        self.owns_window = owns;
    }

    /// Read the system's gamepads (off by default, so tests don't touch the
    /// system's devices): they're opened at the next
    /// [`update`](Self::update), and read every frame after. Exported games
    /// and the editor turn this on.
    pub fn set_gamepads(&mut self, enabled: bool) {
        self.use_gamepads = enabled;
        if !enabled {
            self.gamepads = None;
            self.gamepads_opened = false;
        }
    }

    /// The project's input actions (see [`InputActions`]): every run of the
    /// game starts with these bindings, whatever scripts changed in an
    /// earlier one. Takes effect at the next [`run`](Self::run).
    pub fn set_input_actions(&mut self, actions: InputActions) {
        self.input_actions = actions;
    }

    /// The project's global scripts: script files that run for the whole
    /// game, in every scene, rather than for an entity, from the next
    /// [`run`](Self::run) on (see [`LuaScripting::set_global_scripts`]).
    pub fn set_global_scripts(&mut self, paths: Vec<std::path::PathBuf>) {
        self.lua_scripting.set_global_scripts(paths);
    }

    /// The project's input actions, as given to
    /// [`set_input_actions`](Self::set_input_actions).
    pub fn input_actions(&self) -> &InputActions {
        &self.input_actions
    }

    /// Gamepad events for the game to take in at the next
    /// [`update`](Self::update), as if they came from the gamepads: for
    /// tests, replays, or an embedder reading gamepads itself.
    pub fn queue_gamepad_events(&mut self, events: impl IntoIterator<Item = GamepadEvent>) {
        self.queued_gamepad_events.extend(events);
    }

    /// The render engine painting the game, with its particles.
    pub fn render_engine(&self) -> &RenderEngine {
        &self.render_engine
    }

    /// The input the game saw in the last [`update`](Self::update).
    pub fn input(&self) -> Ref<'_, InputHandler> {
        self.input_handler.borrow()
    }

    /// The game's audio: what plays, the music, the volumes.
    pub fn audio(&self) -> Ref<'_, AudioEngine> {
        self.audio_engine.borrow()
    }

    /// The game's physics world: bodies, contacts, queries.
    pub fn physics_engine(&self) -> Ref<'_, PhysicsEngine> {
        self.physics_engine.borrow()
    }

    /// Keep the game's save data (`save_data` / `load_data` in scripts) in
    /// `save_data`, e.g. [`SaveData::for_game`]. A new runtime keeps it in
    /// memory only.
    pub fn set_save_data(&mut self, save_data: SaveData) {
        *self.save_data.borrow_mut() = save_data;
    }

    /// The game's save data, e.g. to clear it.
    pub fn save_data(&self) -> RefMut<'_, SaveData> {
        self.save_data.borrow_mut()
    }

    /// The scripting session, e.g. to inspect script state in tests.
    pub fn scripting(&self) -> &LuaScripting {
        &self.lua_scripting
    }
}

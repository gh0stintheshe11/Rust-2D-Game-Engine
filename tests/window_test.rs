//! What scripts ask of the game's window: `quit`, fullscreen, its size and
//! the mouse cursor, applied to an exported game's window (the runtime
//! owns it) or only remembered in the editor.

use egui::{CursorIcon, Event, FullOutput, Rect, Vec2, ViewportCommand, ViewportId, pos2, vec2};
use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::render::RenderEngine;
use rust_2d_game_engine::runtime::{GameRuntime, RuntimeState};
use rust_2d_game_engine::scene::SceneManager;

/// A playing game with an empty scene; with `owned`, it has the window to
/// itself, as an exported game.
fn game(owned: bool) -> GameRuntime {
    let mut manager = SceneManager::new();
    let scene = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene).unwrap();
    let mut runtime = GameRuntime::new(
        manager,
        PhysicsEngine::new(),
        RenderEngine::new(),
        InputHandler::new(),
        AudioEngine::new(),
        60,
    );
    runtime.set_owns_window(owned);
    runtime.run().unwrap();
    runtime
}

/// The window a frame is drawn in: its size, and whether it's fullscreen.
struct Window {
    ctx: egui::Context,
    size: Vec2,
    fullscreen: bool,
}

impl Window {
    fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            size: vec2(960.0, 540.0),
            fullscreen: false,
        }
    }

    /// One frame of the game in `area` of the window (all of it without),
    /// with these input events.
    fn frame(
        &self,
        runtime: &mut GameRuntime,
        events: Vec<Event>,
        area: Option<Rect>,
    ) -> FullOutput {
        let mut input = egui::RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), self.size)),
            ..Default::default()
        };
        input
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .fullscreen = Some(self.fullscreen);
        let mut output = self.ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            let area = area.unwrap_or_else(|| ui.max_rect());
            runtime.update(&ctx, ui, area);
        });
        output.textures_delta.clear();
        output
    }
}

/// The commands for the game's window a frame sent (egui sends others of
/// its own, like the theme on the first frame).
fn commands(output: &FullOutput) -> Vec<ViewportCommand> {
    output
        .viewport_output
        .get(&ViewportId::ROOT)
        .map(|viewport| viewport.commands.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|command| {
            matches!(
                command,
                ViewportCommand::Close
                    | ViewportCommand::Fullscreen(_)
                    | ViewportCommand::InnerSize(_)
            )
        })
        .collect()
}

fn exec(runtime: &GameRuntime, code: &str) {
    runtime.scripting().lua().load(code).exec().unwrap();
}

fn eval<T: mlua::FromLua>(runtime: &GameRuntime, expression: &str) -> T {
    runtime
        .scripting()
        .lua()
        .load(format!("return {}", expression))
        .eval()
        .unwrap()
}

/// What `get_window_size()` says.
fn size(runtime: &GameRuntime) -> (f32, f32) {
    runtime
        .scripting()
        .lua()
        .load("return get_window_size()")
        .eval()
        .unwrap()
}

fn error_of(runtime: &GameRuntime, code: &str) -> String {
    eval(
        runtime,
        &format!("tostring(select(2, pcall(function() {} end)))", code),
    )
}

#[test]
fn test_quit_closes_an_exported_games_window() {
    let window = Window::new();
    let mut runtime = game(true);
    window.frame(&mut runtime, vec![], None);
    exec(&runtime, "quit()");
    let output = window.frame(&mut runtime, vec![], None);
    assert!(commands(&output).contains(&ViewportCommand::Close));
    assert_eq!(runtime.get_state(), RuntimeState::Stopped);
    // Once
    let output = window.frame(&mut runtime, vec![], None);
    assert!(!commands(&output).contains(&ViewportCommand::Close));
}

#[test]
fn test_quit_in_the_editor_stops_the_game() {
    let window = Window::new();
    let mut runtime = game(false);
    exec(&runtime, "quit()");
    let output = window.frame(&mut runtime, vec![], None);
    assert_eq!(runtime.get_state(), RuntimeState::Stopped);
    assert!(commands(&output).is_empty(), "the editor's window stays");
    // Playing again starts afresh
    runtime.run().unwrap();
    let output = window.frame(&mut runtime, vec![], None);
    assert_eq!(runtime.get_state(), RuntimeState::Playing);
    assert!(commands(&output).is_empty());
}

#[test]
fn test_scripts_make_the_window_fullscreen_and_size_it() {
    let mut window = Window::new();
    let mut runtime = game(true);
    window.frame(&mut runtime, vec![], None);
    assert_eq!(size(&runtime), (960.0, 540.0));
    assert!(!eval::<bool>(&runtime, "is_fullscreen()"));

    // Asked for: told at once, sent to the window; a size asked for while
    // fullscreen waits until it isn't
    exec(&runtime, "set_window_size(800, 600.4) set_fullscreen(true)");
    assert!(eval::<bool>(&runtime, "is_fullscreen()"));
    assert_eq!(size(&runtime), (800.0, 600.0), "rounded");
    let output = window.frame(&mut runtime, vec![], None);
    assert_eq!(commands(&output), vec![ViewportCommand::Fullscreen(true)]);
    // The window takes a few frames to change: scripts aren't told
    // otherwise meanwhile
    window.frame(&mut runtime, vec![], None);
    assert!(eval::<bool>(&runtime, "is_fullscreen()"));
    window.fullscreen = true;
    window.size = vec2(1920.0, 1080.0);
    window.frame(&mut runtime, vec![], None);
    assert!(eval::<bool>(&runtime, "is_fullscreen()"));
    assert_eq!(size(&runtime), (800.0, 600.0), "still asked for");

    exec(&runtime, "set_fullscreen(false)");
    let output = window.frame(&mut runtime, vec![], None);
    assert_eq!(
        commands(&output),
        vec![
            ViewportCommand::Fullscreen(false),
            ViewportCommand::InnerSize(vec2(800.0, 600.0))
        ]
    );
    window.fullscreen = false;
    window.size = vec2(800.0, 600.0);
    window.frame(&mut runtime, vec![], None);
    assert!(!eval::<bool>(&runtime, "is_fullscreen()"));
    assert_eq!(size(&runtime), (800.0, 600.0));

    // The player resizing the window: that's its size
    window.size = vec2(1024.0, 768.0);
    window.frame(&mut runtime, vec![], None);
    assert_eq!(size(&runtime), (1024.0, 768.0));

    let error = error_of(&runtime, "set_window_size(10, 10)");
    assert!(error.contains("64 to 8192 pixels"), "{}", error);
    let error = error_of(&runtime, "set_window_size(0/0, 600)");
    assert!(error.contains("64 to 8192 pixels"), "{}", error);
}

#[test]
fn test_window_requests_in_the_editor_are_remembered_only() {
    let window = Window::new();
    let mut runtime = game(false);
    let view = Rect::from_min_size(pos2(100.0, 50.0), vec2(640.0, 360.0));
    window.frame(&mut runtime, vec![], Some(view));
    assert_eq!(size(&runtime), (640.0, 360.0), "the game view's");

    exec(&runtime, "set_fullscreen(true) set_window_size(1280, 720)");
    let output = window.frame(&mut runtime, vec![], Some(view));
    assert!(commands(&output).is_empty());
    assert!(eval::<bool>(&runtime, "is_fullscreen()"));
    assert_eq!(size(&runtime), (1280.0, 720.0));
}

#[test]
fn test_scripts_set_the_cursor_over_the_game() {
    let window = Window::new();
    let mut runtime = game(true);
    let view = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
    let over = vec![Event::PointerMoved(pos2(100.0, 100.0))];
    window.frame(&mut runtime, over.clone(), Some(view));
    let output = window.frame(&mut runtime, vec![], Some(view));
    assert_eq!(output.platform_output.cursor_icon, CursorIcon::Default);

    exec(&runtime, r#"set_cursor("crosshair")"#);
    let output = window.frame(&mut runtime, vec![], Some(view));
    assert_eq!(output.platform_output.cursor_icon, CursorIcon::Crosshair);
    exec(&runtime, r#"set_cursor("none")"#);
    let output = window.frame(&mut runtime, vec![], Some(view));
    assert_eq!(output.platform_output.cursor_icon, CursorIcon::None);

    // Not over the game: the window's own
    window.frame(
        &mut runtime,
        vec![Event::PointerMoved(pos2(600.0, 400.0))],
        Some(view),
    );
    let output = window.frame(&mut runtime, vec![], Some(view));
    assert_eq!(output.platform_output.cursor_icon, CursorIcon::Default);

    let error = error_of(&runtime, r#"set_cursor("hand")"#);
    assert!(
        error.contains("no cursor \"hand\"") && error.contains("pointer, crosshair"),
        "{}",
        error
    );
}

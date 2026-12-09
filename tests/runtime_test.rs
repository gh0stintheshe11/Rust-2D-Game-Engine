mod common;

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::render::RenderEngine;
use rust_2d_game_engine::runtime::{CameraMode, GameRuntime, RuntimeState};
use rust_2d_game_engine::scene::{AttributeValue, PhysicsProperties, SceneManager};
use tempfile::TempPath;
use uuid::Uuid;

const FRAME: f32 = 1.0 / 60.0;

fn runtime(scene_manager: SceneManager) -> GameRuntime {
    GameRuntime::new(
        scene_manager,
        PhysicsEngine::new(),
        RenderEngine::new(),
        InputHandler::new(),
        AudioEngine::new(),
        60,
    )
}

/// One scene with a falling box; returns the manager and the box id.
fn falling_box_scene() -> (SceneManager, Uuid) {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let props = PhysicsProperties {
        is_movable: true,
        affected_by_gravity: true,
        ..Default::default()
    };
    let box_id = manager
        .get_scene_mut(scene_id)
        .unwrap()
        .create_physical_entity("box", (0.0, 0.0, 0.0), props)
        .unwrap();
    (manager, box_id)
}

fn box_y(runtime: &GameRuntime, box_id: Uuid) -> f32 {
    runtime
        .get_scene_manager()
        .get_active_scene()
        .unwrap()
        .get_entity(box_id)
        .unwrap()
        .get_y()
}

/// Give `entity` a script with this source, in a temp file removed when the
/// returned path is dropped: keep it until the test ends.
#[must_use]
fn with_script(manager: &mut SceneManager, entity: Uuid, source: &str) -> TempPath {
    let path = common::temp_file("rust2d_runtime_", ".lua");
    std::fs::write(&path, source).unwrap();
    manager
        .get_active_scene_mut()
        .unwrap()
        .get_entity_mut(entity)
        .unwrap()
        .set_script(path.to_path_buf())
        .unwrap();
    path
}

#[test]
fn test_play_pause_resume_reset() {
    let (manager, box_id) = falling_box_scene();
    let mut runtime = runtime(manager);
    assert_eq!(runtime.get_state(), RuntimeState::Stopped);

    // Ticking while stopped does nothing
    runtime.tick(FRAME);
    assert_eq!(box_y(&runtime, box_id), 0.0);

    runtime.run().unwrap();
    assert!(runtime.is_playing());
    for _ in 0..30 {
        runtime.tick(FRAME);
    }
    let fallen = box_y(&runtime, box_id);
    assert!(fallen > 1.0, "the box falls while playing: {}", fallen);

    runtime.pause();
    assert!(runtime.is_paused());
    runtime.tick(FRAME);
    assert_eq!(
        box_y(&runtime, box_id),
        fallen,
        "nothing moves while paused"
    );

    runtime.resume();
    runtime.tick(FRAME);
    assert!(box_y(&runtime, box_id) > fallen);

    runtime.reset();
    assert_eq!(runtime.get_state(), RuntimeState::Stopped);
    assert_eq!(box_y(&runtime, box_id), 0.0, "reset restores the scene");
}

#[test]
fn test_run_without_scenes_fails() {
    let mut runtime = runtime(SceneManager::new());
    assert!(runtime.run().is_err());
    assert_eq!(runtime.get_state(), RuntimeState::Stopped);
}

#[test]
fn test_slow_frames_are_capped() {
    // A 1-second stall runs at most 5 physics steps (and the scripts see the
    // same capped time), instead of a burst of catch-up work
    let (mut manager, box_id) = falling_box_scene();
    let _script = with_script(
        &mut manager,
        box_id,
        "function update(scene_id, entity_id) script_state.state.t = accumulated_time end",
    );
    let (reference, _) = falling_box_scene();

    let mut stalled = runtime(manager);
    stalled.run().unwrap();
    stalled.tick(1.0);

    let mut smooth = runtime(reference);
    smooth.run().unwrap();
    for _ in 0..5 {
        smooth.tick(FRAME);
    }

    let stalled_y = box_y(&stalled, box_id);
    let smooth_y = smooth
        .get_scene_manager()
        .get_active_scene()
        .unwrap()
        .entities
        .values()
        .find(|e| e.name == "box")
        .unwrap()
        .get_y();
    assert!(
        (stalled_y - smooth_y).abs() < 1e-3,
        "{} vs {}",
        stalled_y,
        smooth_y
    );
}

#[test]
fn test_end_game_and_restart() {
    let (mut manager, box_id) = falling_box_scene();
    let _script = with_script(
        &mut manager,
        box_id,
        r#"
        function update(scene_id, entity_id)
            if accumulated_time > 0.1 then end_game() end
        end
        "#,
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();

    for _ in 0..20 {
        runtime.tick(FRAME);
    }
    assert_eq!(runtime.get_state(), RuntimeState::Ended);
    let frozen = box_y(&runtime, box_id);
    runtime.tick(FRAME);
    assert_eq!(
        box_y(&runtime, box_id),
        frozen,
        "an ended game stays frozen"
    );

    runtime.restart().unwrap();
    assert!(runtime.is_playing());
    assert_eq!(
        box_y(&runtime, box_id),
        0.0,
        "restart begins from the initial scene"
    );
}

/// Paint one frame headlessly and return the shapes drawn.
fn paint(runtime: &mut GameRuntime) -> Vec<egui::Shape> {
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        runtime.paint(ui, viewport);
    });
    // Nothing renders here; textures don't need uploading
    output.textures_delta.clear();
    output
        .shapes
        .into_iter()
        .map(|clipped| clipped.shape)
        .collect()
}

/// Collider outlines are the only circles and paths the runtime draws.
fn is_collider_outline(shape: &egui::Shape) -> bool {
    matches!(shape, egui::Shape::Circle(_) | egui::Shape::Path(_))
}

#[test]
fn test_collider_outlines_are_opt_in() {
    let (manager, _) = falling_box_scene();
    let mut runtime = runtime(manager);
    runtime.run().unwrap();

    assert!(
        !paint(&mut runtime).iter().any(is_collider_outline),
        "exported games must not show debug outlines"
    );
    runtime.set_show_colliders(true);
    assert!(paint(&mut runtime).iter().any(is_collider_outline));
}

/// The texts painted in one frame.
fn painted_texts(runtime: &mut GameRuntime) -> Vec<egui::epaint::TextShape> {
    paint(runtime)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => Some(text),
            _ => None,
        })
        .collect()
}

fn font_size(text: &egui::epaint::TextShape) -> f32 {
    text.galley.job.sections[0].format.font_id.size
}

#[test]
fn test_text_is_laid_out_in_the_camera_frame() {
    // A 400 x 300 camera frame centered on (0, 0), painted into an
    // 800 x 600 viewport: the game, and its text, is shown twice as big
    let (mut manager, box_id) = falling_box_scene();
    {
        let scene = manager.get_active_scene_mut().unwrap();
        let camera_id = scene.default_camera.unwrap();
        let camera = scene.get_entity_mut(camera_id).unwrap();
        camera.set_camera_size(400.0, 300.0).unwrap();
    }
    let _script = with_script(
        &mut manager,
        box_id,
        r#"function update(scene_id, entity_id) draw_text("Score: 7", 10, 20) end"#,
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    runtime.tick(FRAME);

    let texts = painted_texts(&mut runtime);
    assert_eq!(texts.len(), 1);
    assert!(
        (texts[0].pos - egui::pos2(20.0, 40.0)).length() < 0.5,
        "{:?}",
        texts[0].pos
    );
    assert_eq!(font_size(&texts[0]), 48.0);

    // In the editor the game is seen through a free camera; the text stays
    // attached to the camera frame. Here the frame's top-left (-200, -150)
    // is at the viewport's top-left, at zoom 1.
    runtime.set_camera_mode(CameraMode::Free {
        position: (-200.0, -150.0),
        zoom: 1.0,
    });
    let texts = painted_texts(&mut runtime);
    assert!(
        (texts[0].pos - egui::pos2(10.0, 20.0)).length() < 0.5,
        "{:?}",
        texts[0].pos
    );
    assert_eq!(font_size(&texts[0]), 24.0);

    // Pausing keeps the last frame's text on screen
    runtime.pause();
    runtime.tick(FRAME);
    assert_eq!(painted_texts(&mut runtime).len(), 1);
}

#[test]
fn test_animations_advance_only_while_playing() {
    let (mut manager, box_id) = falling_box_scene();
    manager
        .get_active_scene_mut()
        .unwrap()
        .get_entity_mut(box_id)
        .unwrap()
        .set_or_create_attribute(
            "animation",
            rust_2d_game_engine::scene::AttributeValue::String("0-3".to_string()),
        )
        .unwrap();
    let mut runtime = runtime(manager);
    let frame = |runtime: &GameRuntime| {
        runtime
            .get_scene_manager()
            .get_active_scene()
            .unwrap()
            .get_entity(box_id)
            .unwrap()
            .get_float("frame")
    };

    runtime.tick(FRAME);
    assert_eq!(frame(&runtime), None, "stopped: nothing plays");

    runtime.run().unwrap();
    for _ in 0..15 {
        runtime.tick(FRAME);
    }
    assert_eq!(frame(&runtime), Some(2.0), "0.25 s at 10 frames per second");

    runtime.pause();
    for _ in 0..30 {
        runtime.tick(FRAME);
    }
    assert_eq!(frame(&runtime), Some(2.0), "frozen while paused");
}

fn lua_number(runtime: &GameRuntime, expression: &str) -> f64 {
    runtime
        .scripting()
        .lua()
        .load(format!("return {}", expression))
        .eval()
        .unwrap()
}

fn lua_exec(runtime: &GameRuntime, code: &str) {
    runtime.scripting().lua().load(code).exec().unwrap();
}

/// The error running `code` raises.
fn lua_error(runtime: &GameRuntime, code: &str) -> String {
    runtime
        .scripting()
        .lua()
        .load(code)
        .exec()
        .unwrap_err()
        .to_string()
}

#[test]
fn test_scripts_switch_scenes() {
    // "main" has a falling box whose script changes scenes on request;
    // "title", where the game starts, switches to main on its first frame
    let (mut manager, box_id) = falling_box_scene();
    let main = manager.active_scene.unwrap();
    let _script = with_script(
        &mut manager,
        box_id,
        r#"
        function init(scene_id, entity_id)
            script_state.state.main_inits = (script_state.state.main_inits or 0) + 1
        end
        function update(scene_id, entity_id)
            local go = script_state.state.go
            if go then
                script_state.state.go = nil
                change_scene(go == "here" and scene_id or go)
            end
        end
        "#,
    );
    let title = manager.create_scene("title").unwrap();
    manager.set_active_scene(title).unwrap();
    let logo = manager
        .get_scene_mut(title)
        .unwrap()
        .create_entity("logo")
        .unwrap();
    let _script = with_script(
        &mut manager,
        logo,
        r#"
        function init(scene_id, entity_id)
            script_state.state.title_inits = (script_state.state.title_inits or 0) + 1
        end
        function update(scene_id, entity_id)
            draw_text("Press start", 0, 0)
            set_gravity(0, 100)
            change_scene("main")
        end
        "#,
    );
    let mut runtime = runtime(manager);
    assert!(runtime.switch_scene(main).is_err(), "no game is running");
    runtime.run().unwrap();
    assert!(
        runtime.switch_scene(Uuid::new_v4()).is_err(),
        "unknown scene"
    );
    let active = |runtime: &GameRuntime| runtime.get_scene_manager().active_scene;

    // The title's first frame switches to main, which gets its own physics
    // world, keeping the gravity the title set
    runtime.tick(FRAME);
    assert_eq!(active(&runtime), Some(main));
    assert!(
        runtime.scripting().hud_texts().is_empty(),
        "the title's text is gone"
    );
    for _ in 0..30 {
        runtime.tick(FRAME);
    }
    // Half a second of falling: about 12.9 at gravity 100, 6.5 at 50
    let fallen = box_y(&runtime, box_id);
    assert!(fallen > 9.0, "y = {}", fallen);
    assert_eq!(lua_number(&runtime, "script_state.state.title_inits"), 1.0);
    assert_eq!(lua_number(&runtime, "script_state.state.main_inits"), 1.0);

    // Switching to the current scene restarts it
    lua_exec(&runtime, "script_state.state.go = 'here'");
    runtime.tick(FRAME);
    assert_eq!(box_y(&runtime, box_id), 0.0, "back where it started");
    runtime.tick(FRAME);
    assert_eq!(
        lua_number(&runtime, "script_state.state.main_inits"),
        2.0,
        "init runs again"
    );

    // Back to the title, which starts over and switches to main again
    lua_exec(&runtime, "script_state.state.go = 'title'");
    runtime.tick(FRAME);
    assert_eq!(active(&runtime), Some(title));
    runtime.tick(FRAME);
    assert_eq!(lua_number(&runtime, "script_state.state.title_inits"), 2.0);
    assert_eq!(active(&runtime), Some(main));

    // Stopping restores the scenes, including which one is active
    runtime.reset();
    assert_eq!(active(&runtime), Some(title));
    assert_eq!(box_y_in(&runtime, main, box_id), 0.0);
}

fn box_y_in(runtime: &GameRuntime, scene_id: Uuid, box_id: Uuid) -> f32 {
    runtime
        .get_scene_manager()
        .get_scene(scene_id)
        .unwrap()
        .get_entity(box_id)
        .unwrap()
        .get_y()
}

/// Run frames through `GameRuntime::update` in an 800 x 700 window whose
/// top 800 x 600 is the game; `after` adds widgets after the game, the way
/// the editor draws its play buttons over it.
struct Window {
    ctx: egui::Context,
    text: String,
}

const GAME_VIEW: egui::Rect =
    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 600.0));

impl Window {
    fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            text: String::new(),
        }
    }

    fn frame(
        &mut self,
        runtime: &mut GameRuntime,
        events: Vec<egui::Event>,
        mut after: impl FnMut(&mut egui::Ui, &mut String),
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 700.0),
            )),
            ..Default::default()
        };
        let text = &mut self.text;
        let mut output = self.ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            runtime.update(&ctx, ui, GAME_VIEW);
            after(ui, text);
        });
        output.textures_delta.clear();
        output
    }
}

fn no_widgets(_: &mut egui::Ui, _: &mut String) {}

fn pointer_at(x: f32, y: f32) -> egui::Event {
    egui::Event::PointerMoved(egui::pos2(x, y))
}

fn left_button(x: f32, y: f32, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: egui::pos2(x, y),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn key(key: egui::Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn close(actual: (f32, f32), expected: (f32, f32)) -> bool {
    (actual.0 - expected.0).abs() < 0.01 && (actual.1 - expected.1).abs() < 0.01
}

#[test]
fn test_pointer_in_game_coordinates() {
    // A 400 x 300 camera at zoom 2, centered on (0, 0): it shows 200 x 150
    // world units, scaled 4 times into the 800 x 600 game view
    let (mut manager, _) = falling_box_scene();
    {
        let scene = manager.get_active_scene_mut().unwrap();
        let camera_id = scene.default_camera.unwrap();
        let camera = scene.get_entity_mut(camera_id).unwrap();
        camera.set_position(0.0, 0.0, 0.0).unwrap();
        camera.set_camera_size(400.0, 300.0).unwrap();
        camera.set_camera_zoom(2.0).unwrap();
    }
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    let mut window = Window::new();

    window.frame(&mut runtime, vec![pointer_at(600.0, 450.0)], no_widgets);
    let world = runtime.input().get_mouse_world_pos();
    let screen = runtime.input().get_mouse_screen_pos();
    assert!(close(world, (50.0, 37.5)), "world {:?}", world);
    assert!(
        close(screen, (300.0, 225.0)),
        "three quarters into the 400 x 300 frame: {:?}",
        screen
    );

    // Seen through the editor's free camera instead
    runtime.set_camera_mode(CameraMode::Free {
        position: (10.0, 20.0),
        zoom: 2.0,
    });
    window.frame(&mut runtime, vec![], no_widgets);
    let world = runtime.input().get_mouse_world_pos();
    assert!(close(world, (310.0, 245.0)), "world {:?}", world);
    // Frame pixels follow the world position: (310 + 100, 245 + 75) * 2
    let screen = runtime.input().get_mouse_screen_pos();
    assert!(close(screen, (820.0, 640.0)), "screen {:?}", screen);
}

#[test]
fn test_editor_widgets_keep_their_input() {
    let (manager, _) = falling_box_scene();
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    let mut window = Window::new();
    let left = egui::PointerButton::Primary;
    // A button over the game's top-left corner, and a text field below it
    let widgets = |focus: bool| {
        move |ui: &mut egui::Ui, text: &mut String| {
            let button = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(100.0, 30.0));
            ui.put(button, egui::Button::new("Pause"));
            let field = egui::Rect::from_min_size(egui::pos2(10.0, 620.0), egui::vec2(200.0, 30.0));
            let response = ui.put(field, egui::TextEdit::singleline(text));
            if focus {
                response.request_focus();
            }
        }
    };

    // Clicking the button: the game doesn't see it
    let mut game_saw_click = false;
    for events in [
        vec![pointer_at(50.0, 25.0)],
        vec![],
        vec![left_button(50.0, 25.0, true)],
        vec![left_button(50.0, 25.0, false)],
    ] {
        window.frame(&mut runtime, events, widgets(false));
        game_saw_click |= runtime.input().is_mouse_button_just_pressed(left);
    }
    assert!(!game_saw_click, "the click was the button's");

    // Clicking the game itself
    window.frame(&mut runtime, vec![pointer_at(400.0, 300.0)], widgets(false));
    window.frame(&mut runtime, vec![], widgets(false));
    window.frame(
        &mut runtime,
        vec![left_button(400.0, 300.0, true)],
        widgets(false),
    );
    assert!(runtime.input().is_mouse_button_just_pressed(left));
    window.frame(
        &mut runtime,
        vec![left_button(400.0, 300.0, false)],
        widgets(false),
    );

    // Typing into the text field: the game doesn't see the keys
    window.frame(&mut runtime, vec![], widgets(true));
    window.frame(&mut runtime, vec![key(egui::Key::A, true)], widgets(false));
    assert!(!runtime.input().is_key_just_pressed(egui::Key::A));
    window.frame(&mut runtime, vec![key(egui::Key::A, false)], widgets(false));

    // Clicking the game takes the keyboard back
    window.frame(
        &mut runtime,
        vec![
            left_button(400.0, 300.0, true),
            left_button(400.0, 300.0, false),
        ],
        widgets(false),
    );
    window.frame(&mut runtime, vec![key(egui::Key::B, true)], widgets(false));
    assert!(runtime.input().is_key_just_pressed(egui::Key::B));
}

#[test]
fn test_drags_over_the_game_keep_the_button_down() {
    // Regression: the game lost the pointer once it moved a few points
    // with the button held, and saw the button released mid-drag
    let (mut runtime, _script) = ui_scene(
        r#"
        function update(scene_id, entity_id)
            local state = script_state.state
            state.held = is_mouse_pressed("left")
            if is_mouse_just_released("left") then
                state.releases = (state.releases or 0) + 1
            end
            state.x = get_mouse_screen_position().x
        end
        "#,
    );
    let mut window = Window::new();
    let held = |runtime: &GameRuntime| lua_string(runtime, "tostring(script_state.state.held)");
    let releases = |runtime: &GameRuntime| lua_number(runtime, "script_state.state.releases or 0");
    window.frame(&mut runtime, vec![pointer_at(100.0, 100.0)], no_widgets);
    window.frame(
        &mut runtime,
        vec![left_button(100.0, 100.0, true)],
        no_widgets,
    );
    assert_eq!(held(&runtime), "true");
    for x in [150.0, 300.0, 500.0] {
        window.frame(&mut runtime, vec![pointer_at(x, 100.0)], no_widgets);
        assert_eq!((held(&runtime), releases(&runtime)), ("true".into(), 0.0));
    }
    assert_eq!(lua_number(&runtime, "script_state.state.x"), 250.0);
    window.frame(
        &mut runtime,
        vec![left_button(500.0, 100.0, false)],
        no_widgets,
    );
    assert_eq!((held(&runtime), releases(&runtime)), ("false".into(), 1.0));
}

#[test]
fn test_clips_play_move_bodies_and_send_events_to_scripts() {
    // The box slides right over a second, saying "half" halfway
    let clip = common::temp_file("rust2d_clip_", ".anim");
    std::fs::write(
        &clip,
        r#"{"length": 1, "looping": true,
            "tracks": [{"attribute": "x", "keys": [{"time": 0, "value": 0}, {"time": 1, "value": 120}]}],
            "events": [{"time": 0.5, "name": "half"}]}"#,
    )
    .unwrap();
    let (mut manager, box_id) = falling_box_scene();
    let _script = with_script(
        &mut manager,
        box_id,
        &format!(
            r#"
            function update(scene_id, entity_id)
                local state = script_state.state
                state.frames = (state.frames or 0) + 1
                if state.frames == 1 then play_clip(scene_id, entity_id, {:?}) end
                if state.frames == 31 then stop_clip(scene_id, entity_id) end
            end
            function on_animation_event(scene_id, entity_id, event, clip)
                local state = script_state.state
                state.events = (state.events or "") .. event .. "@" .. state.frames .. ";"
            end
            "#,
            clip.to_str().unwrap()
        ),
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    let box_x = |runtime: &GameRuntime| {
        runtime
            .get_scene_manager()
            .get_active_scene()
            .unwrap()
            .get_entity(box_id)
            .unwrap()
            .get_x()
    };
    for _ in 0..30 {
        runtime.tick(FRAME);
    }
    // Played from the first frame: 30 frames are half a second
    assert!((box_x(&runtime) - 60.0).abs() < 0.01, "{}", box_x(&runtime));
    assert_eq!(
        lua_string(&runtime, "script_state.state.events"),
        "half@30;"
    );
    // Stopped (before the next frame's clips), it stays: its body went
    // along, so physics leaves it there instead of taking it back to 0
    for _ in 0..30 {
        runtime.tick(FRAME);
    }
    assert!((box_x(&runtime) - 60.0).abs() < 0.01, "{}", box_x(&runtime));
    assert_eq!(
        lua_string(&runtime, "script_state.state.events"),
        "half@30;"
    );

    // Wrong arguments are errors
    for (code, problem) in [
        ("play_clip('x', 'y', 'a.anim')", "scene UUID"),
        ("play_clip(scene_id, entity_id, '')", "empty"),
        (
            "play_clip(scene_id, entity_id, 'a.anim', {speed = -1})",
            "at least 0",
        ),
        (
            "play_clip(scene_id, entity_id, 'a.anim', {loops = true})",
            "unknown option",
        ),
    ] {
        let scene = runtime.get_scene_manager().active_scene.unwrap();
        let code = code
            .replace("scene_id", &format!("'{}'", scene))
            .replace("entity_id", &format!("'{}'", box_id));
        let message = lua_error(&runtime, &code);
        assert!(message.contains(problem), "{}: {}", code, message);
    }
}

#[test]
fn test_animators_play_the_states_scripts_lead_to() {
    // Idle until the script says it's fast; running, its clip says "step"
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_string()
    };
    let idle = file(
        "idle.anim",
        r#"{"length": 1, "looping": true, "tracks": [{"attribute": "pose", "keys": [{"time": 0, "value": 1}]}]}"#,
    );
    let run = file(
        "run.anim",
        r#"{"length": 1, "looping": true, "tracks": [{"attribute": "pose", "keys": [{"time": 0, "value": 2}]}],
            "events": [{"time": 0.25, "name": "step"}]}"#,
    );
    let animator = file(
        "hero.animator",
        &format!(
            r#"{{"start": "idle",
                "states": [{{"name": "idle", "clip": {:?}}}, {{"name": "run", "clip": {:?}}}],
                "transitions": [{{"from": "idle", "to": "run", "when": ["speed > 10"], "blend": 0.1}}]}}"#,
            idle, run
        ),
    );
    let (mut manager, box_id) = falling_box_scene();
    let entity = manager
        .get_active_scene_mut()
        .unwrap()
        .get_entity_mut(box_id)
        .unwrap();
    entity
        .set_or_create_attribute("animator", AttributeValue::String(animator))
        .unwrap();
    entity
        .set_or_create_attribute("speed", AttributeValue::Float(0.0))
        .unwrap();
    let _script = with_script(
        &mut manager,
        box_id,
        r#"
        function update(scene_id, entity_id)
            local state = script_state.state
            state.frames = (state.frames or 0) + 1
            if state.frames == 30 then set_attribute(scene_id, entity_id, "speed", 50) end
            state.seen = get_attribute(scene_id, entity_id, "animator_state")
        end
        function on_animation_event(scene_id, entity_id, event, clip)
            local state = script_state.state
            state.events = (state.events or "") .. event .. ";"
        end
        "#,
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    let pose = |runtime: &GameRuntime| {
        runtime
            .get_scene_manager()
            .get_active_scene()
            .unwrap()
            .get_entity(box_id)
            .unwrap()
            .get_float("pose")
    };
    ticks(&mut runtime, 0.4);
    assert_eq!(lua_string(&runtime, "script_state.state.seen"), "idle");
    assert_eq!(pose(&runtime), Some(1.0));
    ticks(&mut runtime, 0.2);
    assert_eq!(lua_string(&runtime, "script_state.state.seen"), "run");
    ticks(&mut runtime, 0.6);
    assert_eq!(pose(&runtime), Some(2.0), "blended in");
    assert_eq!(lua_string(&runtime, "script_state.state.events"), "step;");

    // Started again, it starts in its start state
    runtime.restart().unwrap();
    runtime.tick(FRAME);
    runtime.tick(FRAME);
    assert_eq!(lua_string(&runtime, "script_state.state.seen"), "idle");
}

#[test]
fn test_breakpoints_pause_after_the_frame_with_the_stack() {
    let (mut manager, box_id) = falling_box_scene();
    let script = with_script(
        &mut manager,
        box_id,
        r#"
local function hop(state)
    state.hops = (state.hops or 0) + 1
end

function update(scene_id, entity_id)
    local state = script_state.state
    hop(state)
    state.after = (state.after or 0) + 1
end
"#,
    );
    let mut runtime = runtime(manager);
    runtime.set_breakpoints(&[(script.to_path_buf(), 3)]);
    runtime.run().unwrap();
    runtime.tick(FRAME);

    // The frame ran to its end, then the game paused
    assert_eq!(runtime.get_state(), RuntimeState::Paused);
    assert_eq!(lua_number(&runtime, "script_state.state.after"), 1.0);
    let hit = runtime.breakpoint().unwrap().clone();
    assert_eq!((hit.file.as_path(), hit.line), (script.as_ref(), 3));
    // hop at line 3, called from update (defined at line 6) at line 8;
    // the engine calls update, so Lua has no name for it
    let calls: Vec<(Option<&str>, Option<usize>, Option<usize>)> = hit
        .stack
        .iter()
        .map(|frame| (frame.function.as_deref(), frame.line, frame.defined))
        .collect();
    assert_eq!(
        calls[..2],
        [(Some("hop"), Some(3), Some(2)), (None, Some(8), Some(6))],
        "{:?}",
        hit.stack
    );
    // Paused, nothing runs; a step plays one frame (and stops again there)
    runtime.tick(FRAME);
    assert_eq!(lua_number(&runtime, "script_state.state.hops"), 1.0);
    runtime.step();
    assert!(runtime.breakpoint().is_none());
    runtime.tick(FRAME);
    assert_eq!(lua_number(&runtime, "script_state.state.hops"), 2.0);
    assert_eq!(runtime.get_state(), RuntimeState::Paused);
    // Without breakpoints it plays on
    runtime.set_breakpoints(&[]);
    runtime.resume();
    runtime.tick(FRAME);
    runtime.tick(FRAME);
    assert_eq!(runtime.get_state(), RuntimeState::Playing);
    assert_eq!(lua_number(&runtime, "script_state.state.hops"), 4.0);
}

#[test]
fn test_the_profile_times_frames_and_scripts() {
    let (mut manager, box_id) = falling_box_scene();
    let script = with_script(
        &mut manager,
        box_id,
        "function update(scene_id, entity_id) local n = 0 for i = 1, 1000 do n = n + i end end",
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    runtime.tick(FRAME);
    let frame = *runtime.profile().last().unwrap();
    assert!(frame.tick > std::time::Duration::ZERO);
    assert!(frame.scripts > std::time::Duration::ZERO);
    assert!(frame.tick >= frame.scripts + frame.physics);
    assert!(
        runtime.profile().scripts().is_empty(),
        "scripts aren't timed"
    );

    runtime.set_script_profiling(true);
    runtime.tick(FRAME);
    let scripts = runtime.profile().scripts();
    assert_eq!(scripts.len(), 1);
    assert_eq!(
        (scripts[0].file.as_path(), scripts[0].calls),
        (script.as_ref(), 1)
    );
    runtime.set_script_profiling(false);
    assert!(runtime.profile().scripts().is_empty());

    // An attribute of the running game set, the body goes along
    runtime
        .set_entity_attribute(
            box_id,
            "x",
            rust_2d_game_engine::scene::AttributeValue::Float(50.0),
        )
        .unwrap();
    runtime.tick(FRAME);
    assert!(
        (runtime
            .get_scene_manager()
            .get_active_scene()
            .unwrap()
            .get_entity(box_id)
            .unwrap()
            .get_x()
            - 50.0)
            .abs()
            < 0.01
    );
}

#[test]
fn test_particles_play_with_the_game() {
    use rust_2d_game_engine::render::ParticleSettings;

    // The box gives off sparks; after 10 frames it bursts and is removed
    let (mut manager, box_id) = falling_box_scene();
    {
        let scene = manager.get_active_scene_mut().unwrap();
        let entity = scene.get_entity_mut(box_id).unwrap();
        for (name, value) in ParticleSettings::default().attributes() {
            entity.set_or_create_attribute(name, value).unwrap();
        }
    }
    let _script = with_script(
        &mut manager,
        box_id,
        r#"
        local frames = 0
        function update(scene_id, entity_id)
            frames = frames + 1
            if frames == 10 then
                emit_particles(scene_id, entity_id, 50)
                remove_entity(scene_id, entity_id)
            end
        end
        "#,
    );
    let mut runtime = runtime(manager);
    let count = |runtime: &GameRuntime| runtime.render_engine().particle_count();
    runtime.tick(FRAME);
    assert_eq!(count(&runtime), 0, "stopped: nothing plays");

    runtime.run().unwrap();
    for _ in 0..9 {
        runtime.tick(FRAME);
    }
    let streamed = count(&runtime);
    assert!(streamed > 0);
    runtime.tick(FRAME);
    assert_eq!(
        count(&runtime),
        streamed + 50,
        "the burst outlives its emitter"
    );

    runtime.pause();
    for _ in 0..30 {
        runtime.tick(FRAME);
    }
    assert_eq!(count(&runtime), streamed + 50, "frozen while paused");
    runtime.resume();
    for _ in 0..90 {
        runtime.tick(FRAME);
    }
    assert_eq!(count(&runtime), 0, "they die");

    // Stopping the game removes them
    runtime.reset();
    runtime.run().unwrap();
    for _ in 0..5 {
        runtime.tick(FRAME);
    }
    assert!(count(&runtime) > 0);
    runtime.reset();
    assert_eq!(count(&runtime), 0);
}

/// A scene seen through a 400 x 300 camera frame filling the 800 x 600
/// game view of [`Window`]: frame pixel (x, y) is at window point (2x, 2y).
/// The script's file lasts as long as the returned path.
fn ui_scene(script: &str) -> (GameRuntime, TempPath) {
    let (mut manager, box_id) = falling_box_scene();
    {
        let scene = manager.get_active_scene_mut().unwrap();
        let camera_id = scene.default_camera.unwrap();
        let camera = scene.get_entity_mut(camera_id).unwrap();
        camera.set_position(0.0, 0.0, 0.0).unwrap();
        camera.set_camera_size(400.0, 300.0).unwrap();
        camera.set_camera_zoom(2.0).unwrap();
    }
    let script = with_script(&mut manager, box_id, script);
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    (runtime, script)
}

#[test]
fn test_text_fields_take_what_is_typed() {
    use rust_2d_game_engine::render::HudItem;

    // A name field at frame pixels (100, 100) to (300, 140): window points
    // (200, 200) to (600, 280); a button under it
    let (mut runtime, _script) = ui_scene(
        r##"
        function update(scene_id, entity_id)
            local state = script_state.state
            local name, submitted, focused = text_field("name", 100, 100, 200, 40,
                {text = state.name or "", placeholder = "Your name", max_length = 8})
            state.name = name
            state.focused = focused
            if submitted then state.submitted = name end
            if is_key_just_pressed("W") then state.jumps = (state.jumps or 0) + 1 end
            button("OK", 100, 160, 100, 40)
        end
        "##,
    );
    let mut window = Window::new();
    let text = |runtime: &GameRuntime, expression: &str| -> String {
        runtime
            .scripting()
            .lua()
            .load(format!("return tostring({})", expression))
            .eval()
            .unwrap()
    };
    let name = |runtime: &GameRuntime| text(runtime, "script_state.state.name");
    let focused = |runtime: &GameRuntime| text(runtime, "script_state.state.focused") == "true";
    let jumps = |runtime: &GameRuntime| lua_number(runtime, "script_state.state.jumps or 0");
    let typed = |text: &str| egui::Event::Text(text.to_string());
    let click = |window: &mut Window, runtime: &mut GameRuntime, x: f32, y: f32| {
        window.frame(runtime, vec![pointer_at(x, y)], no_widgets);
        window.frame(runtime, vec![left_button(x, y, true)], no_widgets);
        window.frame(runtime, vec![left_button(x, y, false)], no_widgets);
    };

    // Not focused, it takes nothing: the game has the keys
    window.frame(
        &mut runtime,
        vec![key(egui::Key::W, true), typed("w")],
        no_widgets,
    );
    window.frame(&mut runtime, vec![key(egui::Key::W, false)], no_widgets);
    assert_eq!((name(&runtime), jumps(&runtime)), (String::new(), 1.0));
    assert!(!focused(&runtime));

    // A click focuses it: what's typed goes in, and the game doesn't see it
    click(&mut window, &mut runtime, 400.0, 240.0);
    assert!(focused(&runtime));
    window.frame(
        &mut runtime,
        vec![key(egui::Key::W, true), typed("w"), typed("ö中")],
        no_widgets,
    );
    window.frame(&mut runtime, vec![key(egui::Key::W, false)], no_widgets);
    assert_eq!((name(&runtime), jumps(&runtime)), ("wö中".to_string(), 1.0));
    // Backspace takes the last character away, again while held
    let backspace = |repeat| egui::Event::Key {
        key: egui::Key::Backspace,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: egui::Modifiers::NONE,
    };
    window.frame(
        &mut runtime,
        vec![backspace(false), backspace(true)],
        no_widgets,
    );
    assert_eq!(name(&runtime), "w");
    // Pasted text without its line breaks, up to max_length characters
    window.frame(
        &mut runtime,
        vec![egui::Event::Paste("abc\ndefghij".to_string())],
        no_widgets,
    );
    assert_eq!(name(&runtime), "wabcdefg");
    // What an input method composes (Chinese, say)
    lua_exec(&runtime, "script_state.state.name = ''");
    let output = window.frame(
        &mut runtime,
        vec![egui::Event::Ime(egui::ImeEvent::Commit("你好".to_string()))],
        no_widgets,
    );
    assert_eq!(name(&runtime), "你好");
    // ...which is on for it: the system knows where its caret is
    let ime = output.platform_output.ime.expect("the input method is on");
    assert!(
        egui::Rect::from_min_max(egui::pos2(200.0, 200.0), egui::pos2(600.0, 280.0))
            .contains(ime.cursor_rect.center())
    );
    match &runtime.scripting().hud()[0] {
        HudItem::TextField(field) => {
            assert!(field.focused && field.text == "你好" && field.placeholder == "Your name");
        }
        other => panic!("the field: {:?}", other),
    }

    // Enter submits it
    window.frame(&mut runtime, vec![key(egui::Key::Enter, true)], no_widgets);
    window.frame(&mut runtime, vec![key(egui::Key::Enter, false)], no_widgets);
    assert_eq!(text(&runtime, "script_state.state.submitted"), "你好");
    // The arrows left and right stay in it; down goes on to the button
    window.frame(
        &mut runtime,
        vec![key(egui::Key::ArrowRight, true)],
        no_widgets,
    );
    window.frame(
        &mut runtime,
        vec![key(egui::Key::ArrowRight, false)],
        no_widgets,
    );
    assert!(focused(&runtime));
    window.frame(
        &mut runtime,
        vec![key(egui::Key::ArrowDown, true)],
        no_widgets,
    );
    window.frame(
        &mut runtime,
        vec![key(egui::Key::ArrowDown, false)],
        no_widgets,
    );
    assert!(!focused(&runtime));
    let output = window.frame(&mut runtime, vec![], no_widgets);
    assert!(
        output.platform_output.ime.is_none(),
        "off without the focus"
    );

    // Esc leaves it, and so does a click beside it
    click(&mut window, &mut runtime, 400.0, 240.0);
    assert!(focused(&runtime));
    window.frame(&mut runtime, vec![key(egui::Key::Escape, true)], no_widgets);
    window.frame(
        &mut runtime,
        vec![key(egui::Key::Escape, false)],
        no_widgets,
    );
    assert!(!focused(&runtime));
    click(&mut window, &mut runtime, 400.0, 240.0);
    click(&mut window, &mut runtime, 100.0, 500.0);
    assert!(!focused(&runtime));
    window.frame(&mut runtime, vec![typed("x")], no_widgets);
    assert_eq!(name(&runtime), "你好");

    // Wrong options are errors
    let message = lua_error(&runtime, "text_field('a', 0, 0, 10, 10, {max_lenght = 3})");
    assert!(
        message.contains("unknown option 'max_lenght'"),
        "{}",
        message
    );
}

#[test]
fn test_buttons_click_when_pressed_and_released_on_them() {
    use rust_2d_game_engine::render::HudItem;

    // A panel, and a button at frame pixels (100, 100) to (200, 140): window
    // points (200, 200) to (400, 280)
    let (mut runtime, _script) = ui_scene(
        r##"
        function update(scene_id, entity_id)
            draw_rect(0, 0, 400, 30, {color = "#00000080", radius = 4})
            if button("Play", 100, 100, 100, 40) then
                script_state.state.clicks = (script_state.state.clicks or 0) + 1
            end
        end
        "##,
    );
    let mut window = Window::new();
    let clicks = |runtime: &GameRuntime| lua_number(runtime, "script_state.state.clicks or 0");
    let background = |runtime: &GameRuntime| match &runtime.scripting().hud()[..] {
        [HudItem::Rect(_), HudItem::Button(button)] => button.background,
        other => panic!("drawn in order: {:?}", other),
    };

    window.frame(&mut runtime, vec![pointer_at(50.0, 50.0)], no_widgets);
    let idle = background(&runtime);
    window.frame(&mut runtime, vec![pointer_at(300.0, 240.0)], no_widgets);
    let hovered = background(&runtime);
    window.frame(
        &mut runtime,
        vec![left_button(300.0, 240.0, true)],
        no_widgets,
    );
    let pressed = background(&runtime);
    assert!(idle != hovered && hovered != pressed && pressed != idle);
    assert_eq!(clicks(&runtime), 0.0, "not before the release");
    window.frame(
        &mut runtime,
        vec![left_button(300.0, 240.0, false)],
        no_widgets,
    );
    assert_eq!(clicks(&runtime), 1.0);
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(clicks(&runtime), 1.0, "once");

    // Pressed elsewhere and released on it: no click
    window.frame(
        &mut runtime,
        vec![left_button(50.0, 50.0, true)],
        no_widgets,
    );
    window.frame(&mut runtime, vec![pointer_at(300.0, 240.0)], no_widgets);
    window.frame(
        &mut runtime,
        vec![left_button(300.0, 240.0, false)],
        no_widgets,
    );
    // Pressed on it and released elsewhere: no click
    window.frame(
        &mut runtime,
        vec![left_button(300.0, 240.0, true)],
        no_widgets,
    );
    window.frame(&mut runtime, vec![pointer_at(50.0, 50.0)], no_widgets);
    window.frame(
        &mut runtime,
        vec![left_button(50.0, 50.0, false)],
        no_widgets,
    );
    assert_eq!(clicks(&runtime), 1.0);
}

#[test]
fn test_ui_drawing_errors_are_reported_to_scripts() {
    let (runtime, _script) = ui_scene("function update(scene_id, entity_id) end");
    let results: Vec<bool> = runtime
        .scripting()
        .lua()
        .load(
            r##"
            return {
                (pcall(draw_rect, 0, 0, -1, 10)),
                (pcall(draw_rect, 0, 0, 10, 10, {colour = "#ffffff"})),
                (pcall(draw_rect, 0, 0, 10, 10, {color = "red"})),
                (pcall(draw_rect, 0/0, 0, 10, 10)),
                (pcall(draw_image, "a.png", 0, 0, {width = 0})),
                (pcall(button, "Go", 0, 0, 10, 10, {size = "big"})),
                (pcall(draw_rect, 0, 0, 10, 10, {outline = "#ff0000", outline_width = 3})),
                (pcall(draw_image, "a.png", 0, 0, {width = 32, opacity = 0.5})),
            }
            "##,
        )
        .eval()
        .unwrap();
    assert_eq!(
        results,
        vec![false, false, false, false, false, false, true, true]
    );
}

#[test]
fn test_scripts_read_gamepads() {
    use rust_2d_game_engine::input::{GamepadAxis, GamepadButton, GamepadEvent};

    let (mut runtime, _script) = ui_scene(
        r#"
        function update(scene_id, entity_id)
            local state = script_state.state
            if is_gamepad_just_pressed("a") then
                state.jumps = (state.jumps or 0) + 1
            end
            state.steer = get_gamepad_axis("left_x")
        end
        "#,
    );
    let mut window = Window::new();
    runtime.queue_gamepad_events([
        GamepadEvent::Connected { gamepad: 0 },
        GamepadEvent::ButtonPressed {
            gamepad: 0,
            button: GamepadButton::South,
        },
        GamepadEvent::AxisMoved {
            gamepad: 0,
            axis: GamepadAxis::LeftStickX,
            value: 1.0,
        },
    ]);
    window.frame(&mut runtime, vec![], no_widgets);
    // Held, not pressed again
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(lua_number(&runtime, "script_state.state.jumps"), 1.0);
    assert_eq!(lua_number(&runtime, "script_state.state.steer"), 1.0);
}

fn lua_string(runtime: &GameRuntime, expression: &str) -> String {
    runtime
        .scripting()
        .lua()
        .load(format!("return {}", expression))
        .eval()
        .unwrap()
}

#[test]
fn test_buttons_take_keyboard_and_gamepad_focus() {
    use rust_2d_game_engine::input::{GamepadAxis, GamepadButton, GamepadEvent};

    // Three buttons, the second the default, at frame pixels (100, 50i) to
    // (200, 50i + 40), and one out of the focus
    let (mut runtime, _script) = ui_scene(
        r##"
        function update(scene_id, entity_id)
            local state = script_state.state
            state.focused = "none"
            for i, label in ipairs({"One", "Two", "Three"}) do
                local clicked, focused = button(label, 100, 50 * i, 100, 40, {default = label == "Two"})
                if clicked then state.pressed = label end
                if focused then state.focused = label end
            end
            local _, hud = button("HUD", 300, 10, 60, 30, {focusable = false})
            if hud then state.focused = "HUD" end
        end
        "##,
    );
    let mut window = Window::new();
    let focused = |runtime: &GameRuntime| lua_string(runtime, "script_state.state.focused");
    let pressed = |runtime: &GameRuntime| lua_string(runtime, "script_state.state.pressed or ''");
    let tap = |window: &mut Window, runtime: &mut GameRuntime, name: egui::Key| {
        window.frame(runtime, vec![key(name, true)], no_widgets);
        window.frame(runtime, vec![key(name, false)], no_widgets);
    };

    window.frame(&mut runtime, vec![], no_widgets);
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(focused(&runtime), "Two", "the default");
    tap(&mut window, &mut runtime, egui::Key::ArrowDown);
    assert_eq!(focused(&runtime), "Three");
    tap(&mut window, &mut runtime, egui::Key::ArrowRight);
    assert_eq!(focused(&runtime), "One", "wrapped around");
    tap(&mut window, &mut runtime, egui::Key::ArrowUp);
    assert_eq!(focused(&runtime), "Three");
    assert_eq!(pressed(&runtime), "");
    tap(&mut window, &mut runtime, egui::Key::Enter);
    assert_eq!(pressed(&runtime), "Three");
    // Shift+Tab goes back
    let shift = egui::Event::ModifiersChanged(egui::Modifiers::SHIFT);
    window.frame(
        &mut runtime,
        vec![shift, key(egui::Key::Tab, true)],
        no_widgets,
    );
    let released = egui::Event::ModifiersChanged(egui::Modifiers::NONE);
    window.frame(
        &mut runtime,
        vec![key(egui::Key::Tab, false), released],
        no_widgets,
    );
    assert_eq!(focused(&runtime), "Two");

    // The d-pad moves it, the stick once per push, and gamepad A presses
    let button = |button, pressed| {
        let event = if pressed {
            GamepadEvent::ButtonPressed { gamepad: 0, button }
        } else {
            GamepadEvent::ButtonReleased { gamepad: 0, button }
        };
        vec![GamepadEvent::Connected { gamepad: 0 }, event]
    };
    let stick = |value| {
        vec![GamepadEvent::AxisMoved {
            gamepad: 0,
            axis: GamepadAxis::LeftStickY,
            value,
        }]
    };
    runtime.queue_gamepad_events(button(GamepadButton::DPadDown, true));
    window.frame(&mut runtime, vec![], no_widgets);
    runtime.queue_gamepad_events(button(GamepadButton::DPadDown, false));
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(focused(&runtime), "Three");
    runtime.queue_gamepad_events(stick(0.9));
    window.frame(&mut runtime, vec![], no_widgets);
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(focused(&runtime), "One", "once, though still pushed");
    runtime.queue_gamepad_events(stick(0.0));
    window.frame(&mut runtime, vec![], no_widgets);
    runtime.queue_gamepad_events(stick(-0.9));
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(focused(&runtime), "Three");
    runtime.queue_gamepad_events(button(GamepadButton::South, true));
    window.frame(&mut runtime, vec![], no_widgets);
    runtime.queue_gamepad_events(button(GamepadButton::South, false));
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(pressed(&runtime), "Three");

    // The mouse moving over a button focuses it, unless it takes no focus
    window.frame(&mut runtime, vec![pointer_at(300.0, 210.0)], no_widgets);
    assert_eq!(focused(&runtime), "Two");
    window.frame(&mut runtime, vec![pointer_at(660.0, 40.0)], no_widgets);
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(focused(&runtime), "Two");
}

/// Press and release a key, a frame each.
fn tap_key(window: &mut Window, runtime: &mut GameRuntime, name: egui::Key) {
    window.frame(runtime, vec![key(name, true)], no_widgets);
    window.frame(runtime, vec![key(name, false)], no_widgets);
}

/// A key pressed and held for `presses` presses (its repeats) in a frame.
fn held_key(name: egui::Key, presses: usize) -> Vec<egui::Event> {
    let mut events = vec![key(name, true)];
    events.extend((1..presses).map(|_| egui::Event::Key {
        key: name,
        physical_key: None,
        pressed: true,
        repeat: true,
        modifiers: egui::Modifiers::NONE,
    }));
    events
}

/// Move the pointer to a window point, then press and release the left
/// button there, a frame each.
fn click_window(window: &mut Window, runtime: &mut GameRuntime, x: f32, y: f32) {
    window.frame(runtime, vec![pointer_at(x, y)], no_widgets);
    window.frame(runtime, vec![left_button(x, y, true)], no_widgets);
    window.frame(runtime, vec![left_button(x, y, false)], no_widgets);
}

/// The rectangle of the widget text scripts drew this frame (the last
/// drawn, on top of others the same).
fn label_area(runtime: &GameRuntime, text: &str) -> Option<((f32, f32), (f32, f32))> {
    use rust_2d_game_engine::render::HudItem;

    runtime
        .scripting()
        .hud()
        .iter()
        .rev()
        .find_map(|item| match item {
            HudItem::Label(label) if label.text == text => Some((label.position, label.size)),
            _ => None,
        })
}

#[test]
fn test_layouts_place_widgets_one_after_another() {
    use rust_2d_game_engine::render::{HudItem, TextAlign};

    // A panel at frame pixels (20, 30), 200 wide with 10 of padding: a
    // title, a row of two buttons sharing its width, room, then a field
    let (mut runtime, _script) = ui_scene(
        r##"
        function update(scene_id, entity_id)
            local state = script_state.state
            ui_layout(20, 30, 200, {padding = 10, spacing = 5, background = "#00000080"})
            label("Options", {height = 30, align = "center"})
            ui_layout({direction = "row", columns = 2})
            button("Yes")
            button("No")
            state.row = {ui_end()}
            ui_space(15)
            text_field("name", {height = 36})
            state.panel = {ui_end()}
            if state.leave_open then ui_layout(0, 0, 50) end
        end
        "##,
    );
    let mut window = Window::new();
    window.frame(&mut runtime, vec![], no_widgets);
    let hud = runtime.scripting().hud().clone();
    let [
        HudItem::Rect(panel),
        HudItem::Label(title),
        HudItem::Button(yes),
        HudItem::Button(no),
        HudItem::TextField(field),
    ] = &hud[..]
    else {
        panic!("drawn in order: {:?}", hud);
    };
    // The panel fits what it holds: 10 + 30 + 5 + 40 + 5 + 15 + 36 + 10
    assert_eq!((panel.position, panel.size), ((20.0, 30.0), (200.0, 151.0)));
    assert_eq!((title.position, title.size), ((30.0, 40.0), (180.0, 30.0)));
    assert_eq!(title.align, TextAlign::Center);
    // The row's columns: (180 - 8) / 2 wide, the style's 40 high
    assert_eq!((yes.position, yes.size), ((30.0, 75.0), (86.0, 40.0)));
    assert_eq!((no.position, no.size), ((124.0, 75.0), (86.0, 40.0)));
    assert_eq!((field.position, field.size), ((30.0, 135.0), (180.0, 36.0)));
    let size = |runtime: &GameRuntime, name: &str| {
        (
            lua_number(runtime, &format!("script_state.state.{}[1]", name)),
            lua_number(runtime, &format!("script_state.state.{}[2]", name)),
        )
    };
    assert_eq!(size(&runtime, "row"), (180.0, 40.0));
    assert_eq!(size(&runtime, "panel"), (200.0, 151.0));

    // A layout left open is reported, and the next frame starts afresh
    lua_exec(&runtime, "script_state.state.leave_open = true");
    window.frame(&mut runtime, vec![], no_widgets);
    window.frame(&mut runtime, vec![], no_widgets);
    assert!(
        rust_2d_game_engine::logger::LOGGER
            .get_console_messages()
            .iter()
            .any(|message| message.text.contains("1 layout(s) not closed with ui_end"))
    );
    assert_eq!(size(&runtime, "panel"), (200.0, 151.0));

    for (code, expected) in [
        ("button('Lost')", "no place to put it"),
        ("ui_end()", "no layout to end"),
        ("ui_layout({})", "no layout to put this one in"),
        ("ui_space(10)", "no layout"),
        (
            "ui_layout(0, 0, 100, {direction = 'diagonal'})",
            "\"column\" or \"row\"",
        ),
        ("label('x', 0, 0, 10)", "expected x, y, width and height"),
        (
            "label('x', 0, 0, 10, 10, {default = true})",
            "unknown option 'default'",
        ),
        (
            "checkbox('c', 'C', true, 0, 0, 10, 10, {default = 'yes'})",
            "wrong type",
        ),
        (
            "slider('s', 0, 0, 0, 10, 10, {min = 1, max = 0})",
            "min below max",
        ),
        (
            "dropdown('d', {'a', {}}, 2, 0, 0, 10, 10)",
            "items must be strings",
        ),
        ("ui_style({colour = '#ffffff'})", "unknown option 'colour'"),
    ] {
        let message = lua_error(&runtime, code);
        assert!(message.contains(expected), "{}: {}", code, message);
    }
}

#[test]
fn test_ui_style_changes_the_widgets_drawn_after_it() {
    use rust_2d_game_engine::render::HudItem;

    let (mut runtime, _script) = ui_scene(
        r##"
        function update(scene_id, entity_id)
            button("Plain", 10, 10, 100, 40)
            ui_style({background = "#ff0000", size = 30, radius = 2})
            button("Red", 10, 60, 100, 40)
            button("Blue", 10, 110, 100, 40, {background = "#0000ff"})
            ui_style()
        end
        "##,
    );
    let mut window = Window::new();
    let buttons = |runtime: &GameRuntime| -> Vec<(egui::Color32, f32, f32)> {
        runtime
            .scripting()
            .hud()
            .iter()
            .filter_map(|item| match item {
                HudItem::Button(button) => {
                    Some((button.background, button.text_size, button.radius))
                }
                _ => None,
            })
            .collect()
    };
    window.frame(&mut runtime, vec![], no_widgets);
    let drawn = buttons(&runtime);
    let red = egui::Color32::from_rgb(255, 0, 0);
    let blue = egui::Color32::from_rgb(0, 0, 255);
    assert_eq!(drawn[1], (red, 30.0, 2.0));
    assert_eq!(drawn[2], (blue, 30.0, 2.0), "its own options first");
    assert!(drawn[0].0 != red && drawn[0].1 == 22.0);
    // ui_style() went back to the engine's look for the next frame
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(buttons(&runtime)[0], drawn[0]);
}

#[test]
fn test_sliders_follow_drags_and_arrows() {
    // A slider at frame pixels (100, 100) to (300, 140): window points
    // (200, 200) to (600, 280). Its knob's center goes from frame x 112
    // to 288
    let (mut runtime, _script) = ui_scene(
        r##"
        function update(scene_id, entity_id)
            local state = script_state.state
            local changed
            state.volume, changed = slider("volume", state.volume or 0.3, 100, 100, 200, 40,
                {step = 0.1})
            if changed then state.changes = (state.changes or 0) + 1 end
        end
        "##,
    );
    let mut window = Window::new();
    let volume = |runtime: &GameRuntime| lua_number(runtime, "script_state.state.volume");
    let changes = |runtime: &GameRuntime| lua_number(runtime, "script_state.state.changes or 0");
    window.frame(&mut runtime, vec![], no_widgets);
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(
        (volume(&runtime), changes(&runtime)),
        (0.3, 0.0),
        "the script's value stands, exactly"
    );

    // Pressed halfway along, then dragged past its end
    window.frame(&mut runtime, vec![pointer_at(400.0, 240.0)], no_widgets);
    window.frame(
        &mut runtime,
        vec![left_button(400.0, 240.0, true)],
        no_widgets,
    );
    assert!(
        (volume(&runtime) - 0.5).abs() < 1e-9,
        "{}",
        volume(&runtime)
    );
    window.frame(&mut runtime, vec![pointer_at(700.0, 100.0)], no_widgets);
    assert_eq!(volume(&runtime), 1.0);
    window.frame(
        &mut runtime,
        vec![left_button(700.0, 100.0, false)],
        no_widgets,
    );
    window.frame(&mut runtime, vec![pointer_at(400.0, 240.0)], no_widgets);
    assert_eq!(
        (volume(&runtime), changes(&runtime)),
        (1.0, 2.0),
        "released, it stays"
    );

    // With the focus (the pointer passed over it), the arrows move it a
    // step, and again while held
    tap_key(&mut window, &mut runtime, egui::Key::ArrowLeft);
    assert!(
        (volume(&runtime) - 0.9).abs() < 1e-9,
        "{}",
        volume(&runtime)
    );
    window.frame(&mut runtime, held_key(egui::Key::ArrowLeft, 3), no_widgets);
    window.frame(
        &mut runtime,
        vec![key(egui::Key::ArrowLeft, false)],
        no_widgets,
    );
    assert!(
        (volume(&runtime) - 0.6).abs() < 1e-9,
        "{}",
        volume(&runtime)
    );
}

#[test]
fn test_checkboxes_toggle_on_clicks_and_enter() {
    let (mut runtime, _script) = ui_scene(
        r##"
        function update(scene_id, entity_id)
            local state = script_state.state
            if state.sound == nil then state.sound = true end
            local changed
            state.sound, changed = checkbox("sound", "Sound", state.sound, 100, 100, 200, 40)
            if changed then state.changes = (state.changes or 0) + 1 end
        end
        "##,
    );
    let mut window = Window::new();
    let sound = |runtime: &GameRuntime| lua_string(runtime, "tostring(script_state.state.sound)");
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(sound(&runtime), "true");
    // A click on its label
    click_window(&mut window, &mut runtime, 500.0, 240.0);
    assert_eq!(sound(&runtime), "false");
    // Enter, with the focus the pointer gave it
    tap_key(&mut window, &mut runtime, egui::Key::Enter);
    assert_eq!(sound(&runtime), "true");
    assert_eq!(lua_number(&runtime, "script_state.state.changes"), 2.0);
}

#[test]
fn test_dropdowns_choose_from_a_list_over_the_others() {
    use rust_2d_game_engine::render::HudItem;

    // A dropdown at frame pixels (100, 50) to (300, 90): the rows of its
    // list go on below it, 40 high, the second over a button
    let (mut runtime, _script) = ui_scene(
        r##"
        function update(scene_id, entity_id)
            local state = script_state.state
            local changed, clicked, focused
            state.size, changed = dropdown("size", {"Small", "Medium", "Large"}, state.size,
                100, 50, 200, 40, {placeholder = "Size"})
            if changed then state.changes = (state.changes or 0) + 1 end
            clicked, focused = button("Under", 100, 130, 200, 40)
            if clicked then state.under = (state.under or 0) + 1 end
            if focused then state.under_focused = true end
        end
        "##,
    );
    let mut window = Window::new();
    let size = |runtime: &GameRuntime| lua_string(runtime, "tostring(script_state.state.size)");
    let under = |runtime: &GameRuntime| lua_number(runtime, "script_state.state.under or 0");
    let under_focused =
        |runtime: &GameRuntime| lua_string(runtime, "tostring(script_state.state.under_focused)");
    let shown = |runtime: &GameRuntime, text: &str| label_area(runtime, text).is_some();

    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(size(&runtime), "nil");
    assert!(shown(&runtime, "Size") && !shown(&runtime, "Medium"));

    // A click opens it: its list goes over what's drawn after it
    click_window(&mut window, &mut runtime, 400.0, 140.0);
    let hud = runtime.scripting().hud().clone();
    let button = hud
        .iter()
        .position(|item| matches!(item, HudItem::Button(_)));
    let medium = hud
        .iter()
        .position(|item| matches!(item, HudItem::Label(label) if label.text == "Medium"));
    assert!(medium > button && button.is_some(), "{:?}", hud);
    // ...on an opaque background: the button doesn't show through
    let list = hud.iter().find_map(|item| match item {
        HudItem::Rect(rect) if rect.position == (100.0, 90.0) => Some(rect.color),
        _ => None,
    });
    assert_eq!(list.map(|color| color.a()), Some(255), "{:?}", hud);

    // The pointer on the list is the dropdown's: the button under its
    // second row isn't focused or clicked
    click_window(&mut window, &mut runtime, 400.0, 300.0);
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(size(&runtime), "2");
    assert!(!shown(&runtime, "Small"), "closed once chosen");
    assert_eq!(
        (under(&runtime), under_focused(&runtime)),
        (0.0, "nil".into())
    );

    // Enter opens it, the arrows go through its list (the focus stays),
    // and Enter chooses
    tap_key(&mut window, &mut runtime, egui::Key::Enter);
    assert!(shown(&runtime, "Large"));
    tap_key(&mut window, &mut runtime, egui::Key::ArrowDown);
    tap_key(&mut window, &mut runtime, egui::Key::Enter);
    assert_eq!(size(&runtime), "3");
    assert_eq!(under_focused(&runtime), "nil");
    // Esc closes it without choosing
    tap_key(&mut window, &mut runtime, egui::Key::Enter);
    tap_key(&mut window, &mut runtime, egui::Key::ArrowUp);
    tap_key(&mut window, &mut runtime, egui::Key::Escape);
    assert!(!shown(&runtime, "Small"));
    assert_eq!(size(&runtime), "3");
    assert_eq!(lua_number(&runtime, "script_state.state.changes"), 2.0);
    // Closed, the arrows move the focus on
    tap_key(&mut window, &mut runtime, egui::Key::ArrowDown);
    assert_eq!(under_focused(&runtime), "true");
}

#[test]
fn test_esc_closing_a_dropdown_or_leaving_a_field_is_not_the_games() {
    use rust_2d_game_engine::input::{GamepadButton, GamepadEvent};

    // Regression: the Esc (or gamepad B) that closed a dropdown's list was
    // also the game's (its "back" action closed the menu too), and the Esc
    // that left a text field showed up as just pressed on the next frame
    // while held. A dropdown at frame pixels (100, 50) to (300, 90), a text
    // field at (100, 200) to (300, 240): window points are twice as far
    let (mut runtime, _script) = ui_scene(
        r##"
        function update(scene_id, entity_id)
            local state = script_state.state
            state.size = dropdown("size", {"Small", "Medium", "Large"}, state.size,
                100, 50, 200, 40)
            state.name = text_field("name", 100, 200, 200, 40, {text = state.name or ""})
            if is_key_just_pressed("Escape") then state.escapes = (state.escapes or 0) + 1 end
            if is_key_pressed("Escape") then state.held = (state.held or 0) + 1 end
            if is_gamepad_just_pressed("b") then state.b = (state.b or 0) + 1 end
        end
        "##,
    );
    let mut window = Window::new();
    let open = |runtime: &GameRuntime| label_area(runtime, "Small").is_some();
    let count = |runtime: &GameRuntime, name: &str| {
        lua_number(runtime, &format!("script_state.state.{} or 0", name))
    };
    let hold_escape = |window: &mut Window, runtime: &mut GameRuntime| {
        window.frame(runtime, vec![key(egui::Key::Escape, true)], no_widgets);
        for _ in 0..3 {
            window.frame(runtime, vec![], no_widgets);
        }
        window.frame(runtime, vec![key(egui::Key::Escape, false)], no_widgets);
        window.frame(runtime, vec![], no_widgets);
    };
    window.frame(&mut runtime, vec![], no_widgets);

    // Esc closes the open list, and the game never sees it, held or not
    click_window(&mut window, &mut runtime, 400.0, 140.0);
    assert!(open(&runtime));
    hold_escape(&mut window, &mut runtime);
    assert!(!open(&runtime));
    assert_eq!(
        (count(&runtime, "escapes"), count(&runtime, "held")),
        (0.0, 0.0)
    );
    // With nothing open, Esc is the game's
    tap_key(&mut window, &mut runtime, egui::Key::Escape);
    assert_eq!(
        (count(&runtime, "escapes"), count(&runtime, "held")),
        (1.0, 1.0)
    );

    // Esc leaves a focused text field, and isn't the game's either
    click_window(&mut window, &mut runtime, 400.0, 440.0);
    hold_escape(&mut window, &mut runtime);
    assert_eq!(
        (count(&runtime, "escapes"), count(&runtime, "held")),
        (1.0, 1.0)
    );
    tap_key(&mut window, &mut runtime, egui::Key::Escape);
    assert_eq!(count(&runtime, "escapes"), 2.0);

    // Gamepad B closes the list too, the game not seeing it
    let pad = |runtime: &mut GameRuntime, window: &mut Window, pressed: bool| {
        let button = GamepadButton::East;
        runtime.queue_gamepad_events([if pressed {
            GamepadEvent::ButtonPressed { gamepad: 0, button }
        } else {
            GamepadEvent::ButtonReleased { gamepad: 0, button }
        }]);
        window.frame(runtime, vec![], no_widgets);
        window.frame(runtime, vec![], no_widgets);
    };
    click_window(&mut window, &mut runtime, 400.0, 140.0);
    assert!(open(&runtime));
    pad(&mut runtime, &mut window, true);
    pad(&mut runtime, &mut window, false);
    assert!(!open(&runtime));
    assert_eq!(count(&runtime, "b"), 0.0);
    pad(&mut runtime, &mut window, true);
    pad(&mut runtime, &mut window, false);
    assert_eq!(count(&runtime, "b"), 1.0);
}

#[test]
fn test_ui_elements_draw_and_their_buttons_work() {
    use rust_2d_game_engine::render::HudItem;

    // A "Go" button at frame pixels (50, 50) to (150, 90) (window points
    // twice that), under a script drawing text; the button's own script
    // counts its clicks, the box's sees ui_clicked
    let (mut manager, box_id) = falling_box_scene();
    {
        let scene = manager.get_active_scene_mut().unwrap();
        let camera_id = scene.default_camera.unwrap();
        let camera = scene.get_entity_mut(camera_id).unwrap();
        camera.set_position(0.0, 0.0, 0.0).unwrap();
        camera.set_camera_size(400.0, 300.0).unwrap();
        camera.set_camera_zoom(2.0).unwrap();
    }
    let button = {
        let scene = manager.get_active_scene_mut().unwrap();
        let button = scene.create_entity("go").unwrap();
        let entity = scene.get_entity_mut(button).unwrap();
        for (name, value) in [
            ("ui", AttributeValue::String("button".into())),
            ("x", AttributeValue::Float(50.0)),
            ("y", AttributeValue::Float(50.0)),
            ("ui_size", AttributeValue::Vector2(100.0, 40.0)),
            ("text", AttributeValue::String("Go".into())),
            ("default", AttributeValue::Boolean(true)),
        ] {
            entity.set_or_create_attribute(name, value).unwrap();
        }
        button
    };
    let _button_script = with_script(
        &mut manager,
        button,
        r#"
        function on_click(scene_id, entity_id)
            local state = script_state.state
            state.clicks = (state.clicks or 0) + 1
        end
        "#,
    );
    let _box_script = with_script(
        &mut manager,
        box_id,
        &format!(
            r#"
            function update(scene_id, entity_id)
                draw_text("over", 0, 0)
                if ui_clicked(scene_id, "{}") then
                    local state = script_state.state
                    state.seen = (state.seen or 0) + 1
                end
            end
            "#,
            button
        ),
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    let mut window = Window::new();
    let count = |runtime: &GameRuntime, name: &str| {
        lua_number(runtime, &format!("script_state.state.{} or 0", name))
    };
    window.frame(&mut runtime, vec![], no_widgets);
    window.frame(&mut runtime, vec![], no_widgets);
    // Drawn under the script's text
    let hud = runtime.scripting().hud().clone();
    let button_at = hud
        .iter()
        .position(|item| matches!(item, HudItem::Button(b) if b.label == "Go"));
    let text_at = hud
        .iter()
        .position(|item| matches!(item, HudItem::Text(t) if t.text == "over"));
    assert!(button_at < text_at && button_at.is_some(), "{:?}", hud);

    // A click: its script's on_click, and ui_clicked once
    click_window(&mut window, &mut runtime, 200.0, 140.0);
    assert_eq!(count(&runtime, "clicks"), 1.0);
    window.frame(&mut runtime, vec![], no_widgets);
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(count(&runtime, "seen"), 1.0);
    // Enter presses it: it has the focus first
    tap_key(&mut window, &mut runtime, egui::Key::Enter);
    assert_eq!(count(&runtime, "clicks"), 2.0);
    // Made a label, it's drawn as one
    runtime
        .set_entity_attribute(button, "ui", AttributeValue::String("label".into()))
        .unwrap();
    window.frame(&mut runtime, vec![], no_widgets);
    let hud = runtime.scripting().hud().clone();
    assert!(
        hud.iter()
            .any(|item| matches!(item, HudItem::Label(label) if label.text == "Go")),
        "a label now: {:?}",
        hud
    );
}

#[test]
fn test_long_dropdowns_scroll_their_list() {
    // A dropdown at frame pixels (100, 50) to (300, 90) whose list shows 3
    // of its 20 choices at a time, 40 high: from y 90 to 210
    let (mut runtime, _script) = ui_scene(
        r##"
        local choices = {}
        for i = 1, 20 do choices[i] = "Choice " .. i end
        function update(scene_id, entity_id)
            local state = script_state.state
            state.pick = dropdown("pick", choices, state.pick or 10, 100, 50, 200, 40, {rows = 3})
        end
        "##,
    );
    let mut window = Window::new();
    let row_top =
        |runtime: &GameRuntime, text: &str| label_area(runtime, text).map(|area| area.0.1);
    let wheel = |dy: f32| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, dy),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };

    // Opened, its choice is in the middle of the list
    click_window(&mut window, &mut runtime, 400.0, 140.0);
    assert_eq!(row_top(&runtime, "Choice 9"), Some(90.0));
    assert_eq!(row_top(&runtime, "Choice 10"), Some(130.0));
    assert_eq!(row_top(&runtime, "Choice 1"), None, "out of view");
    // Held, the arrows go on, the list following
    window.frame(&mut runtime, held_key(egui::Key::ArrowDown, 3), no_widgets);
    window.frame(
        &mut runtime,
        vec![key(egui::Key::ArrowDown, false)],
        no_widgets,
    );
    assert_eq!(row_top(&runtime, "Choice 13"), Some(170.0), "the last row");
    // The wheel scrolls it back to its top, and a click picks
    window.frame(&mut runtime, vec![pointer_at(400.0, 300.0)], no_widgets);
    window.frame(&mut runtime, vec![wheel(6.0); 200], no_widgets);
    assert_eq!(row_top(&runtime, "Choice 1"), Some(90.0));
    window.frame(
        &mut runtime,
        vec![left_button(400.0, 300.0, true)],
        no_widgets,
    );
    window.frame(
        &mut runtime,
        vec![left_button(400.0, 300.0, false)],
        no_widgets,
    );
    assert_eq!(lua_number(&runtime, "script_state.state.pick"), 2.0);
    assert_eq!(row_top(&runtime, "Choice 1"), None, "closed");
}

#[test]
fn test_lists_select_rows_and_scroll() {
    // A list at frame pixels (100, 50) to (300, 150): 5 of its 20 rows,
    // 20 high, show at a time. A button comes before it in the focus order
    let (mut runtime, _script) = ui_scene(
        r##"
        local items = {}
        for i = 1, 20 do items[i] = "Item " .. i end
        function update(scene_id, entity_id)
            local state = script_state.state
            button("Back", 100, 10, 100, 30, {default = true})
            local changed
            state.level, changed = list("levels", items, state.level, 100, 50, 200, 100,
                {row_height = 20})
            if changed then state.changes = (state.changes or 0) + 1 end
        end
        "##,
    );
    let mut window = Window::new();
    let level = |runtime: &GameRuntime| lua_string(runtime, "tostring(script_state.state.level)");
    let row_top =
        |runtime: &GameRuntime, text: &str| label_area(runtime, text).map(|area| area.0.1);
    window.frame(&mut runtime, vec![], no_widgets);
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(row_top(&runtime, "Item 5"), Some(130.0));
    assert_eq!(row_top(&runtime, "Item 7"), None, "out of view");

    // The arrow that brings the focus to it doesn't move its selection
    tap_key(&mut window, &mut runtime, egui::Key::ArrowDown);
    assert_eq!(level(&runtime), "nil");
    tap_key(&mut window, &mut runtime, egui::Key::ArrowDown);
    assert_eq!(level(&runtime), "1");
    // Held, it goes on, and the selected row comes into view
    window.frame(&mut runtime, held_key(egui::Key::ArrowDown, 6), no_widgets);
    window.frame(
        &mut runtime,
        vec![key(egui::Key::ArrowDown, false)],
        no_widgets,
    );
    assert_eq!(level(&runtime), "7");
    assert_eq!(
        row_top(&runtime, "Item 7"),
        Some(130.0),
        "the last row shown"
    );

    // A click selects the row under it: frame y 60 is 50 into the rows
    click_window(&mut window, &mut runtime, 400.0, 120.0);
    assert_eq!(level(&runtime), "3");

    // The wheel scrolls it, as far as its ends
    let wheel = |dy: f32| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, dy),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    window.frame(&mut runtime, vec![wheel(-6.0); 100], no_widgets);
    assert_eq!(row_top(&runtime, "Item 20"), Some(130.0));
    window.frame(&mut runtime, vec![wheel(6.0); 100], no_widgets);
    assert_eq!(row_top(&runtime, "Item 1"), Some(50.0));
    assert_eq!(lua_number(&runtime, "script_state.state.changes"), 3.0);
}

#[test]
fn test_scripts_read_input_actions() {
    use rust_2d_game_engine::input::{GamepadAxis, GamepadEvent, InputActions, InputBinding};

    let (mut manager, box_id) = falling_box_scene();
    let _script = with_script(
        &mut manager,
        box_id,
        r#"
        function update(scene_id, entity_id)
            local state = script_state.state
            state.jump = is_action_pressed("jump")
            state.jumped = (state.jumped or 0) + (is_action_just_pressed("jump") and 1 or 0)
            state.landed = (state.landed or 0) + (is_action_just_released("jump") and 1 or 0)
            state.run = get_action_axis("left", "right")
            state.right = get_action_strength("right")
            state.binding = get_just_pressed_binding() or state.binding or ""
        end
        "#,
    );
    let mut actions = InputActions::new();
    for (name, bindings) in [
        ("jump", &["key:Space", "pad:a"][..]),
        ("left", &["key:A"]),
        ("right", &["key:D", "pad:left_x+"]),
    ] {
        let bindings = bindings
            .iter()
            .map(|text| InputBinding::parse(text).unwrap())
            .collect();
        actions.set(name, bindings).unwrap();
    }
    let mut runtime = runtime(manager);
    runtime.set_input_actions(actions);
    runtime.run().unwrap();
    let mut window = Window::new();
    let state = |runtime: &GameRuntime, name: &str| {
        lua_number(runtime, &format!("script_state.state.{}", name))
    };
    let held = |runtime: &GameRuntime| lua_string(runtime, "tostring(script_state.state.jump)");

    window.frame(&mut runtime, vec![key(egui::Key::Space, true)], no_widgets);
    assert_eq!(
        (held(&runtime).as_str(), state(&runtime, "jumped")),
        ("true", 1.0)
    );
    assert_eq!(
        lua_string(&runtime, "script_state.state.binding"),
        "key:Space"
    );
    window.frame(&mut runtime, vec![], no_widgets);
    assert_eq!(state(&runtime, "jumped"), 1.0, "once per press");
    window.frame(&mut runtime, vec![key(egui::Key::Space, false)], no_widgets);
    assert_eq!(
        (held(&runtime).as_str(), state(&runtime, "landed")),
        ("false", 1.0)
    );

    // Running with the stick, part way
    runtime.queue_gamepad_events([
        GamepadEvent::Connected { gamepad: 0 },
        GamepadEvent::AxisMoved {
            gamepad: 0,
            axis: GamepadAxis::LeftStickX,
            value: 0.6,
        },
    ]);
    window.frame(&mut runtime, vec![], no_widgets);
    let (run, right) = (state(&runtime, "run"), state(&runtime, "right"));
    assert!(run > 0.4 && run < 0.6 && run == right, "{} {}", run, right);

    // Rebound by a script, for this run of the game
    lua_exec(&runtime, r#"set_action_bindings("jump", {"key:Q"})"#);
    assert_eq!(
        lua_string(
            &runtime,
            r#"table.concat(get_action_bindings("jump"), " ")"#
        ),
        "key:Q"
    );
    window.frame(&mut runtime, vec![key(egui::Key::Space, true)], no_widgets);
    window.frame(&mut runtime, vec![key(egui::Key::Space, false)], no_widgets);
    assert_eq!(state(&runtime, "jumped"), 1.0, "Space doesn't jump anymore");
    window.frame(&mut runtime, vec![key(egui::Key::Q, true)], no_widgets);
    assert_eq!(state(&runtime, "jumped"), 2.0);

    // Mistakes are errors that say what's wrong
    let error = |code: &str| {
        lua_string(
            &runtime,
            &format!("tostring(select(2, pcall(function() {} end)))", code),
        )
    };
    let unknown = error(r#"is_action_pressed("fly")"#);
    assert!(
        unknown.contains("unknown input action 'fly'") && unknown.contains("jump, left, right"),
        "{}",
        unknown
    );
    assert!(error(r#"set_action_bindings("jump", {"key:Spcae"})"#).contains("key:Spcae"));
    assert!(error(r#"get_action_axis("left", "up")"#).contains("'up'"));

    // A new run starts with the project's bindings again
    runtime.reset();
    runtime.run().unwrap();
    window.frame(&mut runtime, vec![key(egui::Key::Q, false)], no_widgets);
    window.frame(&mut runtime, vec![key(egui::Key::Space, true)], no_widgets);
    assert_eq!(state(&runtime, "jumped"), 1.0);
}

/// A playing game whose scene has one scripted entity, "actor", without a
/// body (a sprite moved by its attributes), plus the falling box; returns
/// the runtime, the actor's id and its script's file.
fn actor_game(source: &str) -> (GameRuntime, Uuid, TempPath) {
    let (mut manager, _) = falling_box_scene();
    let actor = {
        let scene = manager.get_active_scene_mut().unwrap();
        let id = scene.create_entity("actor").unwrap();
        let entity = scene.get_entity_mut(id).unwrap();
        entity.set_position(0.0, 0.0, 0.0).unwrap();
        entity
            .set_or_create_attribute(
                "lives",
                rust_2d_game_engine::scene::AttributeValue::Integer(0),
            )
            .unwrap();
        id
    };
    let script = with_script(&mut manager, actor, source);
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    (runtime, actor, script)
}

fn ticks(runtime: &mut GameRuntime, seconds: f32) {
    for _ in 0..(seconds * 60.0).round() as usize {
        runtime.tick(1.0 / 60.0);
    }
}

#[test]
fn test_timers_call_back_on_game_time() {
    let (mut runtime, _, _script) = actor_game(
        r#"
        function init(scene_id, entity_id)
            local state = script_state.state
            state.ticks = 0
            after(0.5, function() state.after_at = accumulated_time end)
            every(0.2, function()
                state.ticks = state.ticks + 1
                if state.ticks == 3 then return false end
            end)
            cancel(after(0.1, function() state.cancelled_ran = true end))
            state.failing = every(0.1, function()
                state.failures = (state.failures or 0) + 1
                error("boom")
            end)
        end
        "#,
    );
    ticks(&mut runtime, 0.45);
    assert_eq!(
        lua_string(&runtime, "tostring(script_state.state.after_at)"),
        "nil"
    );
    ticks(&mut runtime, 0.1);
    let after_at = lua_number(&runtime, "script_state.state.after_at");
    assert!(
        (0.5..0.52).contains(&after_at),
        "after fired at {}",
        after_at
    );
    ticks(&mut runtime, 1.0);
    assert_eq!(
        lua_number(&runtime, "script_state.state.ticks"),
        3.0,
        "every stops on false"
    );
    assert_eq!(
        lua_string(&runtime, "tostring(script_state.state.cancelled_ran)"),
        "nil"
    );
    assert_eq!(
        lua_number(&runtime, "script_state.state.failures"),
        1.0,
        "stopped by its error"
    );
    assert_eq!(runtime.scripting().timer_count(), 0);

    // Only scripts' hooks make timers
    let error = lua_string(
        &runtime,
        "tostring(select(2, pcall(after, 1, function() end)))",
    );
    assert!(error.contains("from a script's hooks"), "{}", error);
}

#[test]
fn test_timers_are_bounded_and_checked() {
    let (mut runtime, _, _script) = actor_game(
        r#"
        function init(scene_id, entity_id)
            local state = script_state.state
            state.negative = tostring(select(2, pcall(after, -1, function() end)))
            state.zero = tostring(select(2, pcall(every, 0, function() end)))
            local ok, error = pcall(function()
                for i = 1, 20000 do after(5, function() end) end
            end)
            state.flood = tostring(error)
        end
        "#,
    );
    ticks(&mut runtime, 0.05);
    let text = |name: &str| lua_string(&runtime, &format!("script_state.state.{}", name));
    assert!(
        text("negative").contains("at least 0"),
        "{}",
        text("negative")
    );
    assert!(text("zero").contains("above 0"), "{}", text("zero"));
    assert!(
        text("flood").contains("more than 10000"),
        "{}",
        text("flood")
    );
    assert_eq!(
        runtime.scripting().timer_count(),
        rust_2d_game_engine::scripting::MAX_TIMERS
    );
}

#[test]
fn test_timers_stop_with_their_entity_and_scene() {
    let (mut runtime, actor, _script) = actor_game(
        r#"
        function init(scene_id, entity_id)
            every(0.1, function()
                script_state.state.beats = (script_state.state.beats or 0) + 1
            end)
            tween(entity_id, {x = 500}, 10)
        end
        "#,
    );
    ticks(&mut runtime, 0.35);
    assert_eq!(lua_number(&runtime, "script_state.state.beats"), 3.0);
    assert_eq!(runtime.scripting().timer_count(), 2);
    let scene = runtime.get_scene_manager().active_scene.unwrap();
    lua_exec(
        &runtime,
        &format!(r#"remove_entity("{}", "{}")"#, scene, actor),
    );
    ticks(&mut runtime, 0.5);
    assert_eq!(
        lua_number(&runtime, "script_state.state.beats"),
        3.0,
        "stopped"
    );
    assert_eq!(runtime.scripting().timer_count(), 0);

    // A scene change ends the scene's timers too
    runtime.reset();
    runtime.run().unwrap();
    ticks(&mut runtime, 0.05);
    assert_eq!(runtime.scripting().timer_count(), 2);
    runtime.switch_scene(scene).unwrap();
    assert_eq!(runtime.scripting().timer_count(), 0);
}

#[test]
fn test_tweens_move_attributes_over_time() {
    let (mut runtime, actor, _script) = actor_game(
        r#"
        function init(scene_id, entity_id)
            local state = script_state.state
            tween(entity_id, {x = 100}, 1, {on_done = function()
                state.done = (state.done or 0) + 1
            end})
            tween(entity_id, {y = 100}, 1, {ease = "quad_in", delay = 0.5})
            tween(entity_id, {lives = 3}, 1)
            tween(entity_id, {z = 10}, 1, {loop = "ping_pong"})
            for _, call in ipairs({
                function() tween(entity_id, {color = 1}, 1) end,
                function() tween(entity_id, {x = "far"}, 1) end,
                function() tween(entity_id, {x = 1}, 1, {ease = "wobble"}) end,
                function() tween(entity_id, {x = 1}, 1, {loop = "forever"}) end,
                function() tween(entity_id, {x = 1}, 1, {speed = 2}) end,
                function() tween(entity_id, {x = 1}, -1) end,
                function() tween(entity_id, {}, 1) end,
                function() tween("00000000-0000-0000-0000-000000000000", {x = 1}, 1) end,
            }) do
                local ok, error = pcall(call)
                state.errors = (state.errors or "") .. tostring(error) .. "\n"
            end
        end
        "#,
    );
    let attribute = |runtime: &GameRuntime, name: &str| {
        let manager = runtime.get_scene_manager();
        let entity = manager
            .get_active_scene()
            .unwrap()
            .get_entity(actor)
            .unwrap();
        match &entity.attribute(name).unwrap().value {
            rust_2d_game_engine::scene::AttributeValue::Float(v) => *v,
            rust_2d_game_engine::scene::AttributeValue::Integer(v) => *v as f32,
            other => panic!("{:?}", other),
        }
    };
    ticks(&mut runtime, 0.5);
    let x = attribute(&runtime, "x");
    assert!((x - 50.0).abs() < 2.5, "halfway, linear: x = {}", x);
    assert_eq!(attribute(&runtime, "y"), 0.0, "still waiting");
    assert!((attribute(&runtime, "z") - 5.0).abs() < 0.5);
    // (They started in the first frame, when init ran)
    ticks(&mut runtime, 0.55);
    assert_eq!(attribute(&runtime, "x"), 100.0, "the end, exactly");
    assert_eq!(attribute(&runtime, "lives"), 3.0, "integers are rounded");
    let y = attribute(&runtime, "y");
    assert!((y - 25.0).abs() < 4.0, "quad_in halfway: y = {}", y);
    ticks(&mut runtime, 1.0);
    assert_eq!(lua_number(&runtime, "script_state.state.done"), 1.0, "once");
    assert!(attribute(&runtime, "z").abs() < 0.5, "ping-pong came back");
    assert_eq!(
        runtime.scripting().timer_count(),
        1,
        "only the loop is left"
    );

    let errors = lua_string(&runtime, "script_state.state.errors");
    for expected in [
        "has no attribute 'color'",
        "'x' isn't given a number",
        "unknown ease 'wobble'",
        "unknown loop 'forever'",
        "option 'speed'",
        "at least 0",
        "no attributes to move",
        "isn't in the playing scene",
    ] {
        assert!(errors.contains(expected), "{} in\n{}", expected, errors);
    }
}

#[test]
fn test_tweening_a_body_moves_it() {
    let (mut manager, box_id) = falling_box_scene();
    let _script = with_script(
        &mut manager,
        box_id,
        r#"
        function init(scene_id, entity_id)
            set_gravity(0, 0)
            tween(entity_id, {x = 120}, 0.5)
        end
        "#,
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    ticks(&mut runtime, 1.0);
    let x = runtime
        .get_scene_manager()
        .get_active_scene()
        .unwrap()
        .get_entity(box_id)
        .unwrap()
        .get_x();
    assert!((x - 120.0).abs() < 0.5, "the body went along: x = {}", x);
}

/// A kinematic platform 200 x 20 with its top at y = 100, and a 20 x 20
/// box resting on it near its left end: the manager, the platform and the
/// box.
fn platform_scene() -> (SceneManager, Uuid, Uuid) {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let scene = manager.get_scene_mut(scene_id).unwrap();
    let platform = scene.create_entity("platform").unwrap();
    let props = PhysicsProperties {
        is_movable: true,
        affected_by_gravity: true,
        ..Default::default()
    };
    let box_id = scene
        .create_physical_entity("box", (20.0, 80.0, 0.0), props)
        .unwrap();
    for (id, (x, y), attributes) in [
        (
            platform,
            (0.0, 100.0),
            vec![
                ("has_collision", AttributeValue::Boolean(true)),
                ("is_kinematic", AttributeValue::Boolean(true)),
                ("collider_width", AttributeValue::Float(200.0)),
                ("collider_height", AttributeValue::Float(20.0)),
            ],
        ),
        (
            box_id,
            (20.0, 80.0),
            vec![
                ("collider_width", AttributeValue::Float(20.0)),
                ("collider_height", AttributeValue::Float(20.0)),
            ],
        ),
    ] {
        let entity = scene.get_entity_mut(id).unwrap();
        entity.set_position(x, y, 0.0).unwrap();
        for (name, value) in attributes {
            entity.set_or_create_attribute(name, value).unwrap();
        }
    }
    (manager, platform, box_id)
}

#[test]
fn test_clips_and_tweens_carry_what_rests_on_kinematic_bodies() {
    // Regression: clips and tweens teleported the bodies they moved, which
    // so had no velocity: a box resting on a moving platform stayed behind,
    // and scripts' characters couldn't ride one (get_velocity said 0)
    let clip = common::temp_file("rust2d_clip_", ".anim");
    std::fs::write(
        &clip,
        r#"{"length": 2, "looping": false,
            "tracks": [{"attribute": "x", "keys": [{"time": 0, "value": 0}, {"time": 2, "value": 200}]}]}"#,
    )
    .unwrap();
    // Both move the platform 200 to the right over 2 s, 100 a second
    for (moved_by, start) in [
        (
            "a clip",
            format!(
                "play_clip(scene_id, entity_id, {:?})",
                clip.to_str().unwrap()
            ),
        ),
        ("a tween", "tween(entity_id, {x = 200}, 2)".to_string()),
    ] {
        let (mut manager, platform, box_id) = platform_scene();
        let _script = with_script(
            &mut manager,
            platform,
            &format!(
                "function init(scene_id, entity_id) set_gravity(0, 1500) {} end",
                start
            ),
        );
        let mut runtime = runtime(manager);
        runtime.run().unwrap();
        let x = |runtime: &GameRuntime, id: Uuid| {
            runtime
                .get_scene_manager()
                .get_active_scene()
                .unwrap()
                .get_entity(id)
                .unwrap()
                .get_x()
        };
        let speed = |runtime: &GameRuntime| {
            lua_number(runtime, &format!("(get_velocity('{}'))", platform)) as f32
        };
        ticks(&mut runtime, 1.0);
        assert!((x(&runtime, platform) - 100.0).abs() < 1.0, "{}", moved_by);
        assert!(
            (speed(&runtime) - 100.0).abs() < 1.0,
            "moved by {}, the platform's speed: {}",
            moved_by,
            speed(&runtime)
        );
        assert!(
            x(&runtime, box_id) - 20.0 > 80.0,
            "moved by {}, the box rode along: x = {}",
            moved_by,
            x(&runtime, box_id)
        );
        // At its end it stops, and stays there
        ticks(&mut runtime, 1.5);
        assert!((x(&runtime, platform) - 200.0).abs() < 0.01, "{}", moved_by);
        assert_eq!(speed(&runtime), 0.0, "moved by {}", moved_by);
        ticks(&mut runtime, 0.5);
        assert!(
            (x(&runtime, platform) - 200.0).abs() < 0.01,
            "moved by {}: x = {}",
            moved_by,
            x(&runtime, platform)
        );
    }

    // A clip stopped halfway stops its body there
    let (mut manager, platform, _) = platform_scene();
    let scene_id = manager.active_scene.unwrap();
    manager
        .get_active_scene_mut()
        .unwrap()
        .get_entity_mut(platform)
        .unwrap()
        .set_or_create_attribute(
            "clip",
            AttributeValue::String(clip.to_str().unwrap().to_string()),
        )
        .unwrap();
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    ticks(&mut runtime, 1.0);
    lua_exec(
        &runtime,
        &format!("stop_clip('{}', '{}')", scene_id, platform),
    );
    ticks(&mut runtime, 0.5);
    let platform_x = runtime
        .get_scene_manager()
        .get_active_scene()
        .unwrap()
        .get_entity(platform)
        .unwrap()
        .get_x();
    assert!((platform_x - 100.0).abs() < 2.0, "x = {}", platform_x);
    assert_eq!(
        lua_number(&runtime, &format!("(get_velocity('{}'))", platform)),
        0.0
    );
}

#[test]
fn test_on_destroy_runs_before_the_entity_goes() {
    let (mut manager, box_id) = falling_box_scene();
    let scene_id = manager.active_scene.unwrap();
    let doomed = {
        let scene = manager.get_active_scene_mut().unwrap();
        let id = scene.create_entity("doomed").unwrap();
        scene
            .get_entity_mut(id)
            .unwrap()
            .set_position(42.0, 7.0, 0.0)
            .unwrap();
        id
    };
    let _doomed_script = with_script(
        &mut manager,
        doomed,
        r#"
        function on_destroy(scene_id, entity_id)
            local state = script_state.state
            state.calls = (state.calls or 0) + 1
            state.last_x = get_attribute(scene_id, entity_id, "x")
            -- Removing itself again doesn't run this again
            state.again = remove_entity(scene_id, entity_id)
            error("on_destroy failed, but the entity goes anyway")
        end
        "#,
    );
    let _box_script = with_script(
        &mut manager,
        box_id,
        &format!(
            r#"
            function update(scene_id, entity_id)
                if not script_state.state.removed then
                    script_state.state.removed = remove_entity(scene_id, "{}")
                end
            end
            "#,
            doomed
        ),
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    ticks(&mut runtime, 0.1);
    assert_eq!(lua_number(&runtime, "script_state.state.calls"), 1.0);
    assert_eq!(lua_number(&runtime, "script_state.state.last_x"), 42.0);
    assert_eq!(
        lua_string(&runtime, "tostring(script_state.state.again)"),
        "true"
    );
    assert_eq!(
        lua_string(&runtime, "tostring(script_state.state.removed)"),
        "false",
        "the inner call removed it"
    );
    assert!(
        runtime
            .get_scene_manager()
            .get_scene(scene_id)
            .unwrap()
            .get_entity(doomed)
            .is_err()
    );
}

/// Where the active scene's camera is.
fn camera_position(runtime: &GameRuntime) -> (f32, f32) {
    let manager = runtime.get_scene_manager();
    let scene = manager.get_active_scene().unwrap();
    let camera = scene.get_entity(scene.default_camera.unwrap()).unwrap();
    (camera.get_x(), camera.get_y())
}

fn active_scene_name(runtime: &GameRuntime) -> String {
    runtime
        .get_scene_manager()
        .get_active_scene()
        .unwrap()
        .name
        .clone()
}

/// The falling box, 20 x 10 (its middle is 10 right of and 5 below its x /
/// y), seen through a 400 x 300 camera frame, with a script.
fn camera_scene(source: &str) -> (GameRuntime, Uuid, TempPath) {
    let (mut manager, box_id) = falling_box_scene();
    {
        let scene = manager.get_active_scene_mut().unwrap();
        let camera_id = scene.default_camera.unwrap();
        let camera = scene.get_entity_mut(camera_id).unwrap();
        camera.set_camera_size(400.0, 300.0).unwrap();
        camera.set_position(0.0, 0.0, 0.0).unwrap();
        let entity = scene.get_entity_mut(box_id).unwrap();
        for name in ["collider_width", "collider_height"] {
            let size = if name == "collider_width" { 20.0 } else { 10.0 };
            entity
                .set_or_create_attribute(
                    name,
                    rust_2d_game_engine::scene::AttributeValue::Float(size),
                )
                .unwrap();
        }
    }
    let script = with_script(&mut manager, box_id, source);
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    (runtime, box_id, script)
}

#[test]
fn test_the_camera_follows_an_entity() {
    let (mut runtime, box_id, _script) = camera_scene(
        r#"
        function init(scene_id, entity_id)
            set_gravity(0, 980)
            camera_follow(entity_id)
        end
        function update(scene_id, entity_id)
            local camera = get_camera(scene_id)
            script_state.state.seen_x = get_attribute(scene_id, camera, "x")
            script_state.state.seen_y = get_attribute(scene_id, camera, "y")
        end
        "#,
    );
    let middle = |runtime: &GameRuntime| {
        let manager = runtime.get_scene_manager();
        let entity = manager
            .get_active_scene()
            .unwrap()
            .get_entity(box_id)
            .unwrap();
        (entity.get_x() + 10.0, entity.get_y() + 5.0)
    };
    ticks(&mut runtime, 0.5);
    // Every frame, before scripts run, the camera goes to where the box's
    // middle got to in the last one; scripts see it there
    let falling = middle(&runtime);
    assert!(falling.1 > 50.0, "the box falls: {:?}", falling);
    runtime.tick(1.0 / 60.0);
    let camera = camera_position(&runtime);
    assert!(
        (camera.0 - falling.0).abs() < 1e-3 && (camera.1 - falling.1).abs() < 1e-3,
        "{:?} vs {:?}",
        camera,
        falling
    );
    let seen = (
        lua_number(&runtime, "script_state.state.seen_x") as f32,
        lua_number(&runtime, "script_state.state.seen_y") as f32,
    );
    assert_eq!(seen, camera);

    // Inside bounds: a 400 x 300 frame whose bottom is at y = 150
    let id = box_id.to_string();
    lua_exec(
        &runtime,
        &format!(
            r#"camera_follow("{}", {{bounds = {{x = -1000, y = -1000, width = 2000, height = 1150}}}})"#,
            id
        ),
    );
    ticks(&mut runtime, 1.0);
    let camera = camera_position(&runtime);
    assert!(middle(&runtime).1 > 300.0);
    assert_eq!(camera.1, 0.0, "held at the bounds' bottom");
    assert!((camera.0 - 10.0).abs() < 1e-3);

    // Smoothly: behind the box, catching up
    lua_exec(
        &runtime,
        &format!(r#"camera_follow("{}", {{smoothing = 0.3}})"#, id),
    );
    ticks(&mut runtime, 0.2);
    let (camera, box_middle) = (camera_position(&runtime), middle(&runtime));
    assert!(
        camera.1 > 0.0 && camera.1 < box_middle.1 - 100.0,
        "{:?} {:?}",
        camera,
        box_middle
    );

    // Stopped: the camera stays
    lua_exec(&runtime, "camera_follow(nil)");
    ticks(&mut runtime, 0.2);
    let stopped = camera_position(&runtime);
    ticks(&mut runtime, 0.2);
    assert_eq!(camera_position(&runtime), stopped);

    // Mistakes are errors
    let error = |code: &str| {
        lua_string(
            &runtime,
            &format!("tostring(select(2, pcall(function() {} end)))", code),
        )
    };
    for (code, expected) in [
        (
            r#"camera_follow("00000000-0000-0000-0000-000000000000")"#.to_string(),
            "isn't in the playing scene",
        ),
        (
            format!(r#"camera_follow("{}", {{zoom = 2}})"#, id),
            "unknown option 'zoom'",
        ),
        (
            format!(r#"camera_follow("{}", {{bounds = {{x = 0, y = 0}}}})"#, id),
            "bounds need x, y, width and height",
        ),
        (
            format!(r#"camera_follow("{}", {{smoothing = -1}})"#, id),
            "at least 0",
        ),
        ("camera_shake(-1, 1)".to_string(), "at least 0"),
        ("camera_shake(1, 0)".to_string(), "above 0"),
    ] {
        let message = error(&code);
        assert!(message.contains(expected), "{}: {}", code, message);
    }
}

#[test]
fn test_the_camera_shakes_and_settles() {
    let (mut runtime, _, _script) = camera_scene("function update(scene_id, entity_id) end");
    runtime.tick(1.0 / 60.0);
    let rest = camera_position(&runtime);
    lua_exec(&runtime, "camera_shake(8, 0.5)");
    let mut largest: f32 = 0.0;
    for _ in 0..30 {
        runtime.tick(1.0 / 60.0);
        let at = camera_position(&runtime);
        let offset = (at.0 - rest.0).abs().max((at.1 - rest.1).abs());
        assert!(offset <= 8.0, "{}", offset);
        largest = largest.max(offset);
    }
    assert!(largest > 2.0, "it shook: {}", largest);
    ticks(&mut runtime, 0.1);
    assert_eq!(camera_position(&runtime), rest, "back exactly where it was");
}

#[test]
fn test_scenes_change_through_transitions() {
    let (mut manager, box_id) = falling_box_scene();
    let title = manager.create_scene("title").unwrap();
    let _script = with_script(
        &mut manager,
        box_id,
        r#"
        function update(scene_id, entity_id)
            local state = script_state.state
            state.frames = (state.frames or 0) + 1
            if state.frames == 1 then
                change_scene("title", {seconds = 1})
            elseif state.frames == 10 then
                -- While the frame is being covered, other changes are ignored
                change_scene("main", {seconds = 1})
            end
        end
        "#,
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    let frame = 1.0 / 60.0;
    runtime.tick(frame);
    assert_eq!(runtime.transition_coverage(), 0.0, "starts uncovered");
    // Covering, while the first scene still plays
    let mut covering = Vec::new();
    while active_scene_name(&runtime) == "main" {
        runtime.tick(frame);
        covering.push(runtime.transition_coverage());
        assert!(covering.len() < 40, "the scene changes halfway");
    }
    assert_eq!(covering.len(), 30, "after half a second");
    assert!(
        covering.windows(2).all(|pair| pair[0] < pair[1]),
        "{:?}",
        covering
    );
    assert!((covering[14] - 0.5).abs() < 0.02, "{}", covering[14]);
    assert!(covering[29] > 0.999, "covered when the scene changes");
    assert_eq!(
        runtime.get_scene_manager().active_scene,
        Some(title),
        "to the first scene asked for"
    );

    // Halfway out, a fade through black is half opaque over the frame
    ticks(&mut runtime, 0.25);
    let coverage = runtime.transition_coverage();
    assert!((coverage - 0.5).abs() < 0.02, "{}", coverage);
    let fill = paint(&mut runtime)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.r() == 0 && rect.fill.a() > 0 => Some(rect),
            _ => None,
        })
        .next_back()
        .expect("the transition is painted");
    assert!(
        (i32::from(fill.fill.a()) - 128).abs() <= 3,
        "{:?}",
        fill.fill
    );
    ticks(&mut runtime, 0.3);
    assert_eq!(runtime.transition_coverage(), 0.0, "over");
    assert_eq!(active_scene_name(&runtime), "title");

    // From Rust; a cut calls a transition off
    let main = runtime
        .get_scene_manager()
        .scenes
        .iter()
        .find(|(_, scene)| scene.name == "main")
        .map(|(id, _)| *id)
        .unwrap();
    let wipe = rust_2d_game_engine::render::Transition {
        kind: rust_2d_game_engine::render::TransitionKind::WipeLeft,
        seconds: 0.4,
        color: egui::Color32::WHITE,
    };
    runtime.change_scene_with(main, wipe).unwrap();
    ticks(&mut runtime, 0.1);
    assert!(runtime.transition_coverage() > 0.4);
    runtime.switch_scene(title).unwrap();
    assert_eq!(runtime.transition_coverage(), 0.0);
    assert!(runtime.change_scene_with(Uuid::new_v4(), wipe).is_err());
    runtime.reset();
    assert!(
        runtime.change_scene_with(main, wipe).is_err(),
        "not running"
    );
}

#[test]
fn test_time_scale_slows_and_pauses_the_game() {
    let (mut manager, box_id) = falling_box_scene();
    let _script = with_script(
        &mut manager,
        box_id,
        r#"
        function init(scene_id, entity_id)
            set_gravity(0, 600)
            every(0.25, function()
                script_state.state.beats = (script_state.state.beats or 0) + 1
            end)
        end
        function update(scene_id, entity_id)
            local state = script_state.state
            state.updates = (state.updates or 0) + 1
            state.dt, state.real = delta_time, real_delta_time
        end
        function fixed_update(scene_id, entity_id)
            local state = script_state.state
            state.fixed = (state.fixed or 0) + 1
            state.fixed_dt = delta_time
        end
        "#,
    );
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    let number = |runtime: &GameRuntime, name: &str| {
        lua_number(runtime, &format!("script_state.state.{} or 0", name))
    };
    ticks(&mut runtime, 1.0);
    // fixed_update runs before every physics step: once a frame at 60 Hz,
    // twice in a frame twice as long
    let fixed = number(&runtime, "fixed");
    assert!((59.0..=60.0).contains(&fixed), "{}", fixed);
    runtime.tick(1.0 / 30.0);
    assert_eq!(number(&runtime, "fixed"), fixed + 2.0);
    assert!((number(&runtime, "fixed_dt") - 1.0 / 60.0).abs() < 1e-6);
    assert!(
        (number(&runtime, "dt") - 1.0 / 30.0).abs() < 1e-6,
        "update's dt is the frame's"
    );

    // Paused: the world stands still, but scripts' updates run
    lua_exec(&runtime, "set_time_scale(0)");
    let (y, time, beats, fixed, updates) = (
        box_y(&runtime, box_id),
        lua_number(&runtime, "accumulated_time"),
        number(&runtime, "beats"),
        number(&runtime, "fixed"),
        number(&runtime, "updates"),
    );
    ticks(&mut runtime, 0.5);
    assert_eq!(box_y(&runtime, box_id), y);
    assert_eq!(lua_number(&runtime, "accumulated_time"), time);
    assert_eq!(number(&runtime, "beats"), beats, "timers wait");
    assert_eq!(number(&runtime, "fixed"), fixed);
    assert_eq!(number(&runtime, "updates"), updates + 30.0);
    assert_eq!(number(&runtime, "dt"), 0.0);
    assert!((number(&runtime, "real") - 1.0 / 60.0).abs() < 1e-6);

    // Transitions go by in real time: a paused game changes scenes
    lua_exec(&runtime, "change_scene('main', {seconds = 0.2})");
    ticks(&mut runtime, 0.05);
    assert!(runtime.transition_coverage() > 0.2);
    ticks(&mut runtime, 0.2);
    assert_eq!(runtime.transition_coverage(), 0.0, "over");
    assert_eq!(box_y(&runtime, box_id), 0.0, "the scene started over");

    // Slow motion: half as fast
    lua_exec(&runtime, "set_time_scale(0.5)");
    assert_eq!(lua_number(&runtime, "get_time_scale()"), 0.5);
    let (time, fixed) = (
        lua_number(&runtime, "accumulated_time"),
        number(&runtime, "fixed"),
    );
    ticks(&mut runtime, 1.0);
    let elapsed = lua_number(&runtime, "accumulated_time") - time;
    assert!((elapsed - 0.5).abs() < 1e-3, "{}", elapsed);
    let steps = number(&runtime, "fixed") - fixed;
    assert!((29.0..=31.0).contains(&steps), "{}", steps);

    for bad in ["-1", "11", "0/0"] {
        let error = lua_string(
            &runtime,
            &format!("tostring(select(2, pcall(set_time_scale, {})))", bad),
        );
        assert!(
            error.contains("time scale goes from 0 to 10"),
            "{}: {}",
            bad,
            error
        );
    }
    assert_eq!(runtime.scripting().time_scale(), 0.5);
    runtime.reset();
    runtime.run().unwrap();
    assert_eq!(
        runtime.scripting().time_scale(),
        1.0,
        "every run starts at 1"
    );
}

#[test]
fn test_scripts_draw_in_the_world_and_measure_text() {
    use rust_2d_game_engine::render::{HudItem, game_view};

    let (mut manager, box_id) = falling_box_scene();
    {
        // A camera of the window's size at zoom 2, centered on (0, 0)
        let scene = manager.get_active_scene_mut().unwrap();
        let camera = scene.default_camera.unwrap();
        let camera = scene.get_entity_mut(camera).unwrap();
        camera.set_camera_size(800.0, 600.0).unwrap();
        camera.set_camera_zoom(2.0).unwrap();
    }
    let _script = with_script(
        &mut manager,
        box_id,
        r##"
        function update(scene_id, entity_id)
            local state = script_state.state
            state.w, state.h = measure_text("Hello", {size = 24})
            state.w2 = measure_text("Hello", {size = 48})
            state.wide = measure_text("Hello, world")
            draw_circle(100, 50, 10, {world = true, color = "#ff0000"})
            draw_line(0, 0, 10, 0, {world = true, width = 1})
            draw_text("label", 100, 40, {world = true, align = "center"})
            draw_rect(0, 0, 10, 10)
        end
        "##,
    );
    let mut runtime = runtime(manager);
    runtime.set_camera_mode(CameraMode::Game);
    runtime.run().unwrap();
    // Text can't be measured before the game is drawn
    let early = lua_string(&runtime, "tostring(select(2, pcall(measure_text, 'x')))");
    assert!(early.contains("no window"), "{}", early);

    let ctx = egui::Context::default();
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(GAME_VIEW),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            runtime.update(&ctx, ui, GAME_VIEW);
        });
        output.textures_delta.clear();
        shapes = output
            .shapes
            .into_iter()
            .map(|clipped| clipped.shape)
            .collect();
    }

    // Measured: twice the size is about twice as wide
    let (w, h, w2, wide) = (
        lua_number(&runtime, "script_state.state.w"),
        lua_number(&runtime, "script_state.state.h"),
        lua_number(&runtime, "script_state.state.w2"),
        lua_number(&runtime, "script_state.state.wide"),
    );
    assert!(w > 20.0 && h > 15.0 && wide > w, "{} x {}, {}", w, h, wide);
    assert!((w2 / w - 2.0).abs() < 0.2, "{} then {}", w, w2);

    // The world's drawings apart from the frame's
    let world = runtime.scripting().world_drawings().clone();
    assert!(matches!(
        &world[..],
        [HudItem::Circle(_), HudItem::Line(_), HudItem::Text(_)]
    ));
    assert!(matches!(&runtime.scripting().hud()[..], [HudItem::Rect(_)]));

    // ...painted where the camera shows that place, zoomed with it
    let view = {
        let manager = runtime.get_scene_manager();
        game_view(manager.get_active_scene().unwrap(), (800.0, 600.0)).unwrap()
    };
    let expected = view.camera.world_to_screen((100.0, 50.0));
    let circle = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Circle(circle) if circle.fill == egui::Color32::RED => Some(circle),
            _ => None,
        })
        .expect("the circle is painted");
    assert!(
        (circle.center - egui::pos2(expected.0, expected.1)).length() < 0.01,
        "{:?} isn't at {:?}",
        circle.center,
        expected
    );
    assert_eq!(circle.radius, 10.0 * view.camera.zoom);

    let wrong = lua_string(
        &runtime,
        "tostring(select(2, pcall(measure_text, 'x', {color = '#fff'})))",
    );
    assert!(wrong.contains("expected size or font"), "{}", wrong);
    for (code, expected) in [
        ("draw_line(0, 0, 0/0, 1)", "finite"),
        (
            "draw_line(0, 0, 1, 1, {width = 0})",
            "width must be above 0",
        ),
        ("draw_circle(0, 0, -1)", "at least 0"),
        (
            "draw_rect(0, 0, 1, 1, {world = 1})",
            "world has the wrong type",
        ),
    ] {
        let error = lua_string(
            &runtime,
            &format!("tostring(select(2, pcall(function() {} end)))", code),
        );
        assert!(error.contains(expected), "{}: {}", code, error);
    }
}

#[test]
fn test_scripts_read_where_characters_are() {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let scene = manager.get_scene_mut(scene_id).unwrap();
    let preset = |name: &str| {
        rust_2d_game_engine::scene::attribute_presets()
            .into_iter()
            .find(|preset| preset.name == name)
            .unwrap()
    };
    let mut place = |name: &str, y: f32, presets: &[&str]| {
        let id = scene.create_entity(name).unwrap();
        let entity = scene.get_entity_mut(id).unwrap();
        entity.set_position(0.0, y, 0.0).unwrap();
        for name in presets {
            entity.apply_preset(&preset(name));
        }
        id
    };
    let ground = place("ground", 100.0, &["Static body", "Collider size"]);
    let hero = place("hero", 0.0, &["Character", "Collider size"]);
    let mut runtime = runtime(manager);
    runtime.run().unwrap();
    lua_exec(&runtime, "set_gravity(0, 1000)");
    for _ in 0..60 {
        runtime.tick(FRAME);
    }

    let lua = |runtime: &GameRuntime, code: &str| -> String {
        runtime
            .scripting()
            .lua()
            .load(format!("return tostring({})", code))
            .eval()
            .unwrap()
    };
    assert_eq!(lua(&runtime, &format!("is_on_floor('{}')", hero)), "true");
    assert_eq!(
        lua(&runtime, &format!("get_floor('{}').id", hero)),
        ground.to_string()
    );
    assert_eq!(
        lua(&runtime, &format!("get_floor('{}').normal_y", hero)),
        "-1.0"
    );
    assert_eq!(lua(&runtime, &format!("is_on_wall('{}')", hero)), "false");
    assert_eq!(
        lua(&runtime, &format!("is_on_ceiling('{}')", hero)),
        "false"
    );
    assert_eq!(lua(&runtime, &format!("get_wall('{}')", hero)), "nil");
    // What isn't a character stands on nothing
    assert_eq!(
        lua(&runtime, &format!("is_on_floor('{}')", ground)),
        "false"
    );
    assert_eq!(lua(&runtime, &format!("get_floor('{}')", ground)), "nil");
    // It jumps when its velocity says so, and lands again
    lua_exec(&runtime, &format!("set_velocity('{}', 0, -300)", hero));
    runtime.tick(FRAME);
    assert_eq!(lua(&runtime, &format!("is_on_floor('{}')", hero)), "false");
    for _ in 0..60 {
        runtime.tick(FRAME);
    }
    assert_eq!(lua(&runtime, &format!("is_on_floor('{}')", hero)), "true");
}

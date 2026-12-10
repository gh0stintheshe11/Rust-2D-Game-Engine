//! Global scripts: the project's scripts that run for the whole game, in
//! every scene, rather than for an entity.

mod common;

use std::path::{Path, PathBuf};

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::logger::{ConsoleMessageType, LOGGER};
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::render::RenderEngine;
use rust_2d_game_engine::runtime::GameRuntime;
use rust_2d_game_engine::scene::SceneManager;
use uuid::Uuid;

/// Script lines that append to `script_state.state.log`.
const LOG: &str = r#"
local function log(text)
    local state = script_state.state
    state.log = (state.log or "") .. text .. ";"
end
"#;

/// A file named `name` in the temp folder `dir`, holding `source`.
fn file(dir: &tempfile::TempDir, name: &str, source: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, format!("{}\n{}", LOG, source)).unwrap();
    path
}

/// A playing game with scenes "first" and "second", each with an entity
/// running `entity`, and these global scripts. Returns the runtime and the
/// scenes' ids.
fn game(entity: &Path, globals: Vec<PathBuf>) -> (GameRuntime, Uuid, Uuid) {
    let mut manager = SceneManager::new();
    let first = manager.create_scene("first").unwrap();
    let second = manager.create_scene("second").unwrap();
    for scene in [first, second] {
        let scene = manager.get_scene_mut(scene).unwrap();
        let id = scene.create_entity("thing").unwrap();
        scene
            .get_entity_mut(id)
            .unwrap()
            .add_script(entity.to_path_buf())
            .unwrap();
    }
    manager.set_active_scene(first).unwrap();
    let mut runtime = GameRuntime::new(
        manager,
        PhysicsEngine::new(),
        RenderEngine::new(),
        InputHandler::new(),
        AudioEngine::new(),
        60,
    );
    runtime.set_global_scripts(globals);
    runtime.run().unwrap();
    (runtime, first, second)
}

fn frames(runtime: &mut GameRuntime, count: usize) {
    for _ in 0..count {
        runtime.tick(1.0 / 60.0);
    }
}

fn eval<T: mlua::FromLua>(runtime: &GameRuntime, expression: &str) -> T {
    runtime
        .scripting()
        .lua()
        .load(format!("return {}", expression))
        .eval()
        .unwrap()
}

fn exec(runtime: &GameRuntime, code: &str) {
    runtime.scripting().lua().load(code).exec().unwrap();
}

/// What the scripts logged, and the log emptied.
fn take_log(runtime: &GameRuntime) -> String {
    let log: Option<String> = eval(runtime, "script_state.state.log");
    exec(runtime, "script_state.state.log = nil");
    log.unwrap_or_default()
}

#[test]
fn test_global_scripts_run_in_every_scene_for_the_whole_game() {
    let dir = common::temp_folder("rust2d_globals_");
    let entity = file(
        &dir,
        "thing.lua",
        r#"
        function init(scene_id, entity_id) log("entity init") end
        function update(scene_id, entity_id) log("entity update") end
        "#,
    );
    let game_script = file(
        &dir,
        "game.lua",
        r#"
        function init(scene_id)
            log("global init")
            self.score = 0
            self.updates = 0
            self.steps = 0
            script_state.state.ticks = 0
            -- Its timers go on across scenes
            every(0.1, function() script_state.state.ticks = script_state.state.ticks + 1 end)
        end
        function on_scene_start(scene_id)
            log("global scene " .. scene_id)
        end
        function update(scene_id)
            self.updates = self.updates + 1
            script_state.state.updates = self.updates
            script_state.state.global_self = tostring(self.entity_id) .. " " .. tostring(self.scene_id)
            log("global update")
        end
        function fixed_update(scene_id)
            self.steps = self.steps + 1
            script_state.state.steps = self.steps
        end
        function add(points)
            self.score = self.score + points
            return self.score
        end
        "#,
    );
    let (mut runtime, first, second) = game(&entity, vec![game_script]);
    frames(&mut runtime, 1);
    // Its init and on_scene_start come before the scene's scripts, its
    // update after theirs
    assert_eq!(
        take_log(&runtime),
        format!(
            "global init;global scene {};entity init;entity update;global update;",
            first
        )
    );
    assert_eq!(
        eval::<String>(&runtime, "script_state.state.global_self"),
        "nil nil",
        "no entity, no scene of its own"
    );

    // Others call its functions by its name, as its instance
    assert_eq!(eval::<i64>(&runtime, r#"send("game", "add", 5)"#), 5);
    assert_eq!(eval::<i64>(&runtime, r#"send("game", "add", 3)"#), 8);
    let error = eval::<String>(
        &runtime,
        r#"tostring(select(2, pcall(send, "music", "play")))"#,
    );
    assert!(
        error.contains("no entity or global script \"music\""),
        "{}",
        error
    );

    // Another scene: it starts again, the global script goes on
    frames(&mut runtime, 29);
    let ticks: i64 = eval(&runtime, "script_state.state.ticks");
    assert!(ticks >= 4, "{} ticks in half a second", ticks);
    take_log(&runtime);
    exec(&runtime, r#"change_scene("second")"#);
    frames(&mut runtime, 2);
    let log = take_log(&runtime);
    assert!(
        log.contains(&format!(
            "global scene {};entity init;entity update;global update;",
            second
        )),
        "{}",
        log
    );
    assert!(!log.contains("global init"), "{}", log);
    assert_eq!(eval::<i64>(&runtime, r#"send("game", "add", 1)"#), 9);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.updates"), 32);
    assert!(eval::<i64>(&runtime, "script_state.state.steps") >= 30);
    frames(&mut runtime, 30);
    assert!(eval::<i64>(&runtime, "script_state.state.ticks") >= ticks + 4);

    // A scene started again starts for it again
    take_log(&runtime);
    exec(&runtime, r#"change_scene("second")"#);
    frames(&mut runtime, 2);
    assert!(take_log(&runtime).contains(&format!("global scene {};", second)));

    // A new Play starts it afresh
    runtime.reset();
    runtime.run().unwrap();
    frames(&mut runtime, 1);
    assert!(take_log(&runtime).starts_with("global init;"));
    assert_eq!(eval::<i64>(&runtime, r#"send("game", "add", 2)"#), 2);
}

#[test]
fn test_a_broken_global_script_doesnt_stop_the_others() {
    let dir = common::temp_folder("rust2d_globals_");
    let entity = file(&dir, "thing.lua", "function update() log(\"entity\") end");
    let broken = file(
        &dir,
        "broken.lua",
        r#"
        function init(scene_id) error("no init") end
        function update(scene_id) log("broken update") end
        "#,
    );
    let fine = file(
        &dir,
        "fine.lua",
        r#"function update(scene_id) log("fine update") end"#,
    );
    let (mut runtime, ..) = game(&entity, vec![broken.clone(), fine]);
    frames(&mut runtime, 3);
    assert_eq!(
        take_log(&runtime),
        "entity;fine update;".repeat(3),
        "its hooks wait"
    );
    let told: u32 = LOGGER
        .get_console_messages()
        .iter()
        .filter(|message| {
            message.message_type == ConsoleMessageType::Error
                && message.text.contains("a global script")
                && message.text.contains("no init")
        })
        .map(|message| message.count)
        .sum();
    assert_eq!(told, 1, "told once");
}

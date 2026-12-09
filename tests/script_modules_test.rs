//! Script modules (`require`) and data files (`load_json`, `load_text`):
//! what scripts read from the project besides their own files.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::logger::{ConsoleMessageType, LOGGER};
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::project::ProjectManager;
use rust_2d_game_engine::render::RenderEngine;
use rust_2d_game_engine::runtime::GameRuntime;
use rust_2d_game_engine::scene::SceneManager;

/// Scripts find modules and data files in the current project, which is
/// global: the tests here take turns.
static PROJECT_IN_USE: Mutex<()> = Mutex::new(());

/// A project folder of its own, the current project while the returned
/// lock is held; removed with what it holds when the guard is dropped.
fn project() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let lock = PROJECT_IN_USE.lock().unwrap_or_else(|e| e.into_inner());
    let folder = common::temp_folder("rust2d_modules_");
    ProjectManager::set_project_path(folder.path().to_string_lossy().into_owned());
    (lock, folder)
}

/// Write `contents` to the project file at `path` (`assets/scripts/a.lua`),
/// with its folders, modified `age_secs` seconds after an hour ago: files
/// rewritten with a greater age differ in time even on coarse clocks.
fn write(project: &Path, path: &str, contents: &str, age_secs: u64) -> PathBuf {
    let file = path
        .split('/')
        .fold(project.to_path_buf(), |file, part| file.join(part));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, contents).unwrap();
    let time = SystemTime::now() - Duration::from_secs(3600) + Duration::from_secs(age_secs);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(time)
        .unwrap();
    file
}

/// A playing game whose scene has an entity per script file given, each
/// running that file.
fn game(scripts: &[&Path]) -> GameRuntime {
    let mut manager = SceneManager::new();
    let scene = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene).unwrap();
    let scene = manager.get_scene_mut(scene).unwrap();
    for (index, script) in scripts.iter().enumerate() {
        let id = scene.create_entity(&format!("entity {}", index)).unwrap();
        scene
            .get_entity_mut(id)
            .unwrap()
            .add_script(script.to_path_buf())
            .unwrap();
    }
    let mut runtime = GameRuntime::new(
        manager,
        PhysicsEngine::new(),
        RenderEngine::new(),
        InputHandler::new(),
        AudioEngine::new(),
        60,
    );
    runtime.run().unwrap();
    runtime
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

/// The error a Lua statement raises, as text.
fn error_of(runtime: &GameRuntime, code: &str) -> String {
    eval(
        runtime,
        &format!("tostring(select(2, pcall(function() {} end)))", code),
    )
}

/// How many times the console was told an error that mentions `text`.
fn errors_mentioning(text: &str) -> u32 {
    LOGGER
        .get_console_messages()
        .iter()
        .filter(|message| {
            message.message_type == ConsoleMessageType::Error && message.text.contains(text)
        })
        .map(|message| message.count)
        .sum()
}

#[test]
fn test_scripts_share_modules_loaded_once() {
    let (_lock, folder) = project();
    let project = folder.path();
    write(
        project,
        "assets/scripts/lib/counter.lua",
        r#"
        script_state.state.loads = (script_state.state.loads or 0) + 1
        local M = {}
        function M.double(x) return x * 2 end
        return M
        "#,
        0,
    );
    // No return: its top-level variables are what require gives
    write(
        project,
        "assets/scripts/lib/plain.lua",
        r#"
        greeting = "hi"
        function shout(text) return text:upper() end
        "#,
        0,
    );
    write(
        project,
        "assets/scripts/lib/pack/init.lua",
        r#"return {name = "pack", counter = require("lib.counter")}"#,
        0,
    );
    let a = write(
        project,
        "assets/scripts/a.lua",
        r#"
        local counter = require("lib.counter")
        local plain = require("lib.plain")
        function update()
            script_state.state.a = counter.double(21)
            script_state.state.shout = plain.shout(plain.greeting)
            script_state.state.leaked = tostring(greeting)
        end
        "#,
        0,
    );
    let b = write(
        project,
        "assets/scripts/b.lua",
        r#"
        local counter = require("lib/counter.lua")
        local pack = require("lib.pack")
        function update()
            script_state.state.b = counter.double(5)
            script_state.state.same = tostring(pack.counter == counter)
            script_state.state.pack = pack.name
        end
        "#,
        0,
    );
    let mut runtime = game(&[&a, &b]);
    frames(&mut runtime, 3);

    let state = |key: &str| eval::<mlua::Value>(&runtime, &format!("script_state.state.{}", key));
    assert_eq!(eval::<i64>(&runtime, "script_state.state.a"), 42);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.b"), 10);
    assert_eq!(
        eval::<i64>(&runtime, "script_state.state.loads"),
        1,
        "every script gets the same module, run once"
    );
    assert_eq!(eval::<String>(&runtime, "script_state.state.same"), "true");
    assert_eq!(eval::<String>(&runtime, "script_state.state.pack"), "pack");
    assert_eq!(eval::<String>(&runtime, "script_state.state.shout"), "HI");
    assert_eq!(
        eval::<String>(&runtime, "script_state.state.leaked"),
        "nil",
        "a module's variables are its own"
    );
    assert!(state("a").is_integer());
}

#[test]
fn test_module_errors_say_what_went_wrong() {
    let (_lock, folder) = project();
    let project = folder.path();
    write(
        project,
        "assets/scripts/loop/first.lua",
        r#"return require("loop.second")"#,
        0,
    );
    write(
        project,
        "assets/scripts/loop/second.lua",
        r#"return require("loop.first")"#,
        0,
    );
    write(
        project,
        "assets/scripts/broken.lua",
        "local x = nil\nreturn x.field",
        0,
    );
    let runtime = game(&[]);

    let missing = error_of(&runtime, r#"require("enemies.dragon")"#);
    assert!(
        missing.contains("require(\"enemies.dragon\")")
            && missing.contains("assets/scripts/enemies/dragon.lua"),
        "{}",
        missing
    );
    let odd = error_of(&runtime, r#"require("../secret")"#);
    assert!(odd.contains("not a module name"), "{}", odd);
    let looped = error_of(&runtime, r#"require("loop.first")"#);
    assert!(
        looped.contains("loop/first.lua -> loop/second.lua -> loop/first.lua"),
        "{}",
        looped
    );
    let broken = error_of(&runtime, r#"require("broken")"#);
    assert!(
        broken.contains("broken.lua:2:") && broken.contains("index"),
        "the module's file and line: {}",
        broken
    );
    // Neither stays loaded half way: requiring them again says the same
    assert_eq!(error_of(&runtime, r#"require("broken")"#), broken);
    assert_eq!(error_of(&runtime, r#"require("loop.first")"#), looped);
}

#[test]
fn test_a_changed_module_reloads_the_scripts_requiring_it() {
    let (_lock, folder) = project();
    let project = folder.path();
    let module = "assets/scripts/reloaded/value.lua";
    write(project, module, "return {value = 1}", 0);
    let user = write(
        project,
        "assets/scripts/reloaded/user.lua",
        r#"
        local m = require("reloaded.value")
        function update()
            script_state.state.value = m.value
        end
        "#,
        0,
    );
    let mut runtime = game(&[&user]);
    frames(&mut runtime, 2);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.value"), 1);

    write(project, module, "return {value = 2}", 10);
    frames(&mut runtime, 2);
    assert_eq!(
        eval::<i64>(&runtime, "script_state.state.value"),
        2,
        "the script requiring it loaded again"
    );

    // A broken module: the script keeps running as it was, and the error
    // is told once, not every frame
    write(project, module, "return {value = ", 20);
    frames(&mut runtime, 5);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.value"), 2);
    let told = errors_mentioning("reloaded/user.lua");
    assert_eq!(told, 1, "the error is told once");

    write(project, module, "return {value = 3}", 30);
    frames(&mut runtime, 2);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.value"), 3);
    assert_eq!(errors_mentioning("reloaded/user.lua"), told);
}

#[test]
fn test_data_files_load_as_lua_values() {
    let (_lock, folder) = project();
    let project = folder.path();
    write(
        project,
        "assets/data/items.json",
        "\u{feff}{\"sword\": {\"damage\": 3, \"weight\": 1.5, \"tags\": [\"sharp\", \"metal\"]},\n \"nothing\": null}",
        0,
    );
    write(project, "assets/data/broken.json", "{\n  \"a\": 1,\n}", 0);
    write(project, "assets/dialogue.txt", "Hello!\nBye.", 0);
    write(project, "secret.txt", "not for scripts", 0);
    let runtime = game(&[]);

    let items = r#"load_json("assets/data/items.json")"#;
    assert_eq!(eval::<i64>(&runtime, &format!("{}.sword.damage", items)), 3);
    assert_eq!(
        eval::<String>(&runtime, &format!("math.type({}.sword.damage)", items)),
        "integer"
    );
    assert_eq!(
        eval::<f64>(&runtime, &format!("{}.sword.weight", items)),
        1.5
    );
    assert_eq!(
        eval::<String>(&runtime, &format!("{}.sword.tags[2]", items)),
        "metal"
    );
    assert_eq!(eval::<i64>(&runtime, &format!("#{}.sword.tags", items)), 2);
    assert_eq!(
        eval::<String>(&runtime, &format!("tostring({}.nothing)", items)),
        "nil"
    );
    assert_eq!(
        eval::<String>(&runtime, r#"load_text("assets/dialogue.txt")"#),
        "Hello!\nBye."
    );

    let invalid = error_of(&runtime, r#"load_json("assets/data/broken.json")"#);
    assert!(
        invalid.contains("load_json(\"assets/data/broken.json\"): invalid JSON")
            && invalid.contains("line 3"),
        "{}",
        invalid
    );
    let missing = error_of(&runtime, r#"load_text("assets/none.txt")"#);
    assert!(missing.contains("no such file"), "{}", missing);
    for outside in ["secret.txt", "assets/../secret.txt"] {
        let error = error_of(&runtime, &format!("load_text({:?})", outside));
        assert!(
            error.contains("only files in the project's assets"),
            "{}",
            error
        );
    }
}

//! Script instances: every entity runs each of its scripts as an instance
//! with its own `self`, entities can run several scripts, and scripts call
//! each other with `send`.

mod common;

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::render::RenderEngine;
use rust_2d_game_engine::runtime::GameRuntime;
use rust_2d_game_engine::scene::{Entity, SceneManager};
use tempfile::TempPath;
use uuid::Uuid;

/// A script file with this source, removed when the returned path is
/// dropped.
fn script(source: &str) -> TempPath {
    let path = common::temp_file("rust2d_instances_", ".lua");
    std::fs::write(&path, source).unwrap();
    path
}

/// A playing game whose scene, "main", has an entity per `(name, scripts)`
/// running those of `scripts`, in that order; "prefabs" holds templates the
/// same way. Returns the runtime and the ids of the "main" entities.
fn game(
    entities: &[(&str, &[&TempPath])],
    templates: &[(&str, &[&TempPath])],
) -> (GameRuntime, Vec<Uuid>) {
    let mut manager = SceneManager::new();
    let main = manager.create_scene("main").unwrap();
    let prefabs = manager.create_scene("prefabs").unwrap();
    manager.set_active_scene(main).unwrap();
    let mut ids = Vec::new();
    for (scene, list) in [(main, entities), (prefabs, templates)] {
        let scene = manager.get_scene_mut(scene).unwrap();
        for (name, scripts) in list {
            let id = scene.create_entity(name).unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            for script in scripts.iter() {
                entity.add_script(script.to_path_buf()).unwrap();
            }
            if scene.name == "main" {
                ids.push(id);
            }
        }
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
    (runtime, ids)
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

/// The error a Lua statement raises, as text.
fn error_of(runtime: &GameRuntime, code: &str) -> String {
    eval(
        runtime,
        &format!("tostring(select(2, pcall(function() {} end)))", code),
    )
}

/// Script lines that append to `script_state.state.log`.
const LOG: &str = r#"
local function log(text)
    local state = script_state.state
    state.log = (state.log or "") .. text .. ";"
end
"#;

#[test]
fn test_entities_sharing_a_script_have_their_own_self() {
    let counter = script(
        r#"
        local started = 0 -- shared by every entity running this file
        script_state.state.top_level_self = tostring(self)

        function init(scene_id, entity_id)
            self.count = 0
            self.name = get_entity_name(scene_id, entity_id)
            started = started + 1
        end

        function update(scene_id, entity_id)
            self.count = self.count + 1
            script_state.state[self.name] = table.concat({
                self.count, started,
                tostring(self.entity_id == entity_id), tostring(self.scene_id == scene_id),
            }, " ")
        end
        "#,
    );
    let (mut runtime, _) = game(&[("a", &[&counter]), ("b", &[&counter])], &[]);
    frames(&mut runtime, 3);
    let state = |name: &str| eval::<String>(&runtime, &format!("script_state.state.{}", name));
    assert_eq!(state("a"), "3 2 true true");
    assert_eq!(state("b"), "3 2 true true");
    assert_eq!(
        state("top_level_self"),
        "false",
        "no instance at the top level"
    );
}

#[test]
fn test_self_follows_its_instance_into_timers_helpers_and_new_tables() {
    let source = r#"
        -- A helper outside the hooks sees the instance that called it
        local function remember(key, value)
            script_state.state[self.name .. "_" .. key] = value
        end

        function init(scene_id, entity_id)
            self = {name = get_entity_name(scene_id, entity_id), hits = 10}
            after(0.05, function()
                self.hits = self.hits + 1
                remember("hits", self.hits)
            end)
        end

        function update(scene_id, entity_id)
            remember("seen", self.hits)
        end
        "#;
    let file = script(source);
    let (mut runtime, _) = game(&[("a", &[&file]), ("b", &[&file])], &[]);
    frames(&mut runtime, 1);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.a_seen"), 10);
    frames(&mut runtime, 5);
    // A table assigned to self in init is the instance's self from then on
    for name in ["a", "b"] {
        assert_eq!(
            eval::<i64>(&runtime, &format!("script_state.state.{}_hits", name)),
            11,
            "{}'s timer ran as {}",
            name,
            name
        );
        assert_eq!(
            eval::<i64>(&runtime, &format!("script_state.state.{}_seen", name)),
            11
        );
    }
    // Outside the scripts, there's no self
    assert!(error_of(&runtime, "return self.hits").contains("nil"));
}

#[test]
fn test_entities_run_several_scripts_in_order() {
    let health = script(&format!(
        "{}{}",
        LOG,
        r#"
        function init(scene_id, entity_id) self.hp = 3; log("health init") end
        function update(scene_id, entity_id) log("health update " .. self.hp) end
        function hit(amount) self.hp = self.hp - amount; return self.hp end
        function on_destroy(scene_id, entity_id) log("health gone " .. self.hp) end
        "#
    ));
    let mover = script(&format!(
        "{}{}",
        LOG,
        r#"
        function init(scene_id, entity_id) self.hp = "not mine"; log("mover init") end
        function update(scene_id, entity_id) log("mover update") end
        function hit(amount) log("mover hit") end
        function on_destroy(scene_id, entity_id) log("mover gone") end
        "#
    ));
    let (mut runtime, ids) = game(&[("hero", &[&health, &mover])], &[]);
    frames(&mut runtime, 1);
    let log = |runtime: &GameRuntime| eval::<String>(runtime, "script_state.state.log");
    assert_eq!(
        log(&runtime),
        "health init;health update 3;mover init;mover update;"
    );

    // send reaches the first script with the function, as its instance
    exec(&runtime, "script_state.state.log = ''");
    let left: i64 = eval(&runtime, &format!("send('{}', 'hit', 2)", ids[0]));
    assert_eq!(left, 1);
    frames(&mut runtime, 1);
    assert_eq!(log(&runtime), "health update 1;mover update;");

    // Removed: each script's on_destroy, with its own self
    exec(&runtime, "script_state.state.log = ''");
    let scene = runtime.get_scene_manager().active_scene.unwrap();
    exec(
        &runtime,
        &format!("remove_entity('{}', '{}')", scene, ids[0]),
    );
    assert_eq!(log(&runtime), "health gone 1;mover gone;");
}

#[test]
fn test_send_calls_another_entitys_function() {
    let bullet = script(
        r#"
        function init(scene_id, entity_id) self.speed = 1 end
        function launch(speed) self.speed = self.speed + speed; return self.speed, "launched" end
        function boom() error("the bullet blew up") end
        "#,
    );
    let gun = script(
        r##"
        function update(scene_id, entity_id)
            local state = script_state.state
            if state.fired then return end
            state.fired = true
            -- Spawned this frame: its init runs before launch
            local id = spawn(scene_id, "prefabs/bullet", 0, 0)
            state.speed, state.word = send(id, "launch", 5)
            state.nothing = select("#", send(id, "no_such_function"))
            state.itself = send(entity_id, "echo", "hi")
            state.boom = tostring(select(2, pcall(send, id, "boom")))
        end
        function echo(text) return text .. "!" end
        "##,
    );
    let (mut runtime, _) = game(&[("gun", &[&gun])], &[("bullet", &[&bullet])]);
    frames(&mut runtime, 1);
    let state = |name: &str| eval::<mlua::Value>(&runtime, &format!("script_state.state.{}", name));
    assert_eq!(state("speed").as_i64(), Some(6), "init ran first: 1 + 5");
    assert_eq!(
        eval::<String>(&runtime, "script_state.state.word"),
        "launched"
    );
    assert_eq!(state("nothing").as_i64(), Some(0), "no function: nothing");
    assert_eq!(eval::<String>(&runtime, "script_state.state.itself"), "hi!");
    assert!(
        eval::<String>(&runtime, "script_state.state.boom").contains("the bullet blew up"),
        "errors reach the sender"
    );

    let missing = error_of(
        &runtime,
        "send('00000000-0000-0000-0000-000000000000', 'launch')",
    );
    assert!(
        missing.contains("isn't in the playing scene"),
        "{}",
        missing
    );
}

#[test]
fn test_self_is_put_back_after_calls_that_fail() {
    // Two entities run this file: "a" calls into "b", whose calls fail
    let file = script(
        r#"
        script_state.peek = function() return tostring(self) end

        function init(scene_id, entity_id) self.name = get_entity_name(scene_id, entity_id) end
        function fail() self.failed = true; error("b failed") end
        function name() return self.name end

        function update(scene_id, entity_id)
            local state = script_state.state
            if self.name == "a" and not state.done then
                state.done = true
                local b = find_entity(scene_id, "b")
                state.failure = tostring(select(2, pcall(send, b, "fail")))
                state.after_failure = self.name
                state.nested = send(b, "name")
                state.after_nested = self.name
            elseif self.name == "b" then
                error("b's update failed")
            end
        end
        "#,
    );
    let (mut runtime, _) = game(&[("a", &[&file]), ("b", &[&file])], &[]);
    frames(&mut runtime, 2);
    let state = |name: &str| eval::<String>(&runtime, &format!("script_state.state.{}", name));
    assert!(
        state("failure").contains("b failed"),
        "{}",
        state("failure")
    );
    assert_eq!(state("after_failure"), "a", "a's self came back");
    assert_eq!(state("nested"), "b");
    assert_eq!(state("after_nested"), "a");
    // b's update failed: outside the instances, no self again
    assert_eq!(eval::<String>(&runtime, "script_state.peek()"), "false");
}

#[test]
fn test_scripts_are_added_and_removed_while_playing() {
    let counter = script(
        r#"
        function init(scene_id, entity_id)
            self.n = 0
            every(10, function() end)
        end
        function update(scene_id, entity_id)
            self.n = self.n + 1
            script_state.state.n = self.n
        end
        "#,
    );
    let other = script(
        r#"
        function update(scene_id, entity_id) script_state.state.other = true end
        "#,
    );
    let (mut runtime, ids) = game(&[("box", &[])], &[]);
    let id = ids[0];
    let path = counter.to_string_lossy().replace('\\', "/");
    exec(&runtime, &format!("add_script('{}', '{}')", id, path));
    frames(&mut runtime, 2);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.n"), 2);
    assert_eq!(runtime.scripting().timer_count(), 1);
    assert!(
        error_of(&runtime, &format!("add_script('{}', '{}')", id, path))
            .contains("attached already")
    );

    // Removed: it stops, and so does its timer
    let removed: bool = eval(&runtime, &format!("remove_script('{}', '{}')", id, path));
    assert!(removed);
    frames(&mut runtime, 2);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.n"), 2);
    assert_eq!(runtime.scripting().timer_count(), 0);
    let again: bool = eval(&runtime, &format!("remove_script('{}', '{}')", id, path));
    assert!(!again, "not attached anymore");

    // Added back: a new instance, starting over
    exec(&runtime, &format!("add_script('{}', '{}')", id, path));
    frames(&mut runtime, 1);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.n"), 1);

    // set_script replaces them all
    let other_path = other.to_string_lossy().replace('\\', "/");
    exec(&runtime, &format!("set_script('{}', '{}')", id, other_path));
    frames(&mut runtime, 1);
    assert_eq!(eval::<i64>(&runtime, "script_state.state.n"), 1);
    assert!(eval::<bool>(&runtime, "script_state.state.other"));
    let entity_scripts = runtime
        .get_scene_manager()
        .get_active_scene()
        .unwrap()
        .get_entity(id)
        .unwrap()
        .scripts
        .clone();
    assert_eq!(entity_scripts, [other.to_path_buf()]);
}

#[test]
fn test_scene_files_keep_several_scripts_and_read_old_ones() {
    let mut entity = Entity::new(Uuid::new_v4(), "hero").unwrap();
    entity.add_script("assets/scripts/a.lua".into()).unwrap();
    entity.add_script("assets/scripts/b.lua".into()).unwrap();
    assert!(entity.add_script("assets/scripts/a.lua".into()).is_err());
    let json = serde_json::to_value(&entity).unwrap();
    assert_eq!(
        json["scripts"],
        serde_json::json!(["assets/scripts/a.lua", "assets/scripts/b.lua"])
    );
    assert_eq!(
        serde_json::from_value::<Entity>(json.clone()).unwrap(),
        entity
    );

    // Files from before entities had several: one script, or none
    let mut old = json.clone();
    let object = old.as_object_mut().unwrap();
    object.remove("scripts");
    object.insert(
        "script".to_string(),
        serde_json::json!("assets/scripts/a.lua"),
    );
    let read: Entity = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(
        read.scripts,
        [std::path::PathBuf::from("assets/scripts/a.lua")]
    );
    old["script"] = serde_json::Value::Null;
    assert!(
        serde_json::from_value::<Entity>(old)
            .unwrap()
            .scripts
            .is_empty()
    );

    assert!(
        entity
            .remove_script(std::path::Path::new("assets/scripts/a.lua"))
            .is_ok()
    );
    assert!(
        entity
            .remove_script(std::path::Path::new("assets/scripts/a.lua"))
            .is_err()
    );
    entity.set_script("assets/scripts/c.lua".into()).unwrap();
    assert_eq!(
        entity.scripts,
        [std::path::PathBuf::from("assets/scripts/c.lua")]
    );
}

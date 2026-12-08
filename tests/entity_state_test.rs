//! Entities shown or hidden, active or set aside, tagged, and found by tag
//! or by place.

mod common;

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::physics::{PhysicsEngine, QueryOptions};
use rust_2d_game_engine::render::{HIDDEN_OPACITY, RenderEngine};
use rust_2d_game_engine::runtime::GameRuntime;
use rust_2d_game_engine::scene::{
    AttributeValue, Entity, PhysicsProperties, Scene, SceneManager, validate_tag,
};
use tempfile::TempPath;
use uuid::Uuid;

fn png(width: u32, height: u32) -> TempPath {
    let path = common::temp_file("rust2d_state_", ".png");
    image::RgbaImage::new(width, height).save(&path).unwrap();
    path
}

fn script(source: &str) -> TempPath {
    let path = common::temp_file("rust2d_state_", ".lua");
    std::fs::write(&path, source).unwrap();
    path
}

/// A body of `size` with its top-left corner at `position`.
fn body(
    scene: &mut Scene,
    name: &str,
    position: (f32, f32),
    size: (f32, f32),
    moves: bool,
) -> Uuid {
    let properties = PhysicsProperties {
        is_movable: moves,
        affected_by_gravity: moves,
        ..Default::default()
    };
    let id = scene
        .create_physical_entity(name, (position.0, position.1, 0.0), properties)
        .unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    for (attribute, value) in [("collider_width", size.0), ("collider_height", size.1)] {
        entity
            .set_or_create_attribute(attribute, AttributeValue::Float(value))
            .unwrap();
    }
    id
}

fn play(manager: SceneManager) -> GameRuntime {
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

fn y_of(runtime: &GameRuntime, id: Uuid) -> f32 {
    let manager = runtime.get_scene_manager();
    manager
        .get_active_scene()
        .unwrap()
        .get_entity(id)
        .unwrap()
        .get_y()
}

#[test]
fn test_hidden_and_inactive_entities_are_drawn_only_while_editing() {
    let image = png(8, 8);
    let mut scene = Scene::new("s").unwrap();
    let ids: Vec<Uuid> = ["shown", "hidden", "inactive"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let id = scene.create_entity(name).unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            entity.set_position(i as f32 * 10.0, 0.0, 0.0).unwrap();
            entity.add_image(image.to_path_buf()).unwrap();
            id
        })
        .collect();
    scene.get_entity_mut(ids[1]).unwrap().visible = false;
    scene.get_entity_mut(ids[2]).unwrap().active = false;
    assert!(
        !scene.is_visible(scene.get_entity(ids[2]).unwrap()),
        "inactive: not drawn"
    );

    let mut render = RenderEngine::new();
    render.update_viewport_size(800.0, 600.0);
    let queue = render.render(&scene);
    let drawn: Vec<Uuid> = queue.iter().map(|entry| entry.entity_id).collect();
    assert_eq!(drawn, [ids[0]]);

    // The editor shows them faded, to see and pick them
    render.set_show_hidden(true);
    let queue = render.render(&scene);
    let tint = |id: Uuid| {
        queue
            .iter()
            .find(|entry| entry.entity_id == id)
            .unwrap()
            .tint
    };
    assert_eq!(tint(ids[0]), egui::Color32::WHITE);
    let faded = egui::Color32::WHITE.gamma_multiply(HIDDEN_OPACITY);
    assert_eq!((tint(ids[1]), tint(ids[2])), (faded, faded));
}

#[test]
fn test_inactive_entities_are_set_aside_until_activated() {
    let floor_script = script(
        r#"
        function init(scene_id, entity_id) script_state.state.floor_init = true end
        function update(scene_id, entity_id)
            script_state.state.floor_updates = (script_state.state.floor_updates or 0) + 1
        end
        function open() return "opened" end
        "#,
    );
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let scene = manager.get_scene_mut(scene_id).unwrap();
    let floor = body(scene, "floor", (0.0, 100.0), (400.0, 20.0), false);
    let early = body(scene, "early", (50.0, 0.0), (20.0, 20.0), true);
    let late = body(scene, "late", (150.0, 0.0), (20.0, 20.0), true);
    for id in [floor, late] {
        scene.get_entity_mut(id).unwrap().active = false;
    }
    scene
        .get_entity_mut(floor)
        .unwrap()
        .add_script(floor_script.to_path_buf())
        .unwrap();
    let mut runtime = play(manager);
    runtime
        .scripting()
        .lua()
        .load("set_gravity(0, 1000)")
        .exec()
        .unwrap();
    frames(&mut runtime, 60);
    // The floor isn't there: the early box fell through it; the late box
    // stands still; the floor's scripts wait
    assert!(
        y_of(&runtime, early) > 150.0,
        "y = {}",
        y_of(&runtime, early)
    );
    assert_eq!(y_of(&runtime, late), 0.0);
    assert_eq!(
        eval::<Option<bool>>(&runtime, "script_state.state.floor_init"),
        None
    );
    assert!(
        runtime
            .physics_engine()
            .query_point((200.0, 110.0), QueryOptions::default())
            .is_empty()
    );
    assert_eq!(
        eval::<String>(&runtime, &format!("tostring(is_active('{}'))", floor)),
        "false"
    );

    // Functions sent to it run (its init first)
    let answer: String = eval(&runtime, &format!("send('{}', 'open')", floor));
    assert_eq!(answer, "opened");
    assert_eq!(
        eval::<Option<bool>>(&runtime, "script_state.state.floor_init"),
        Some(true)
    );
    assert_eq!(
        eval::<Option<i64>>(&runtime, "script_state.state.floor_updates"),
        None
    );

    // Activated: the floor holds the late box, and its update runs
    runtime
        .scripting()
        .lua()
        .load(format!(
            "set_active('{}', true) set_active('{}', true)",
            floor, late
        ))
        .exec()
        .unwrap();
    frames(&mut runtime, 90);
    assert!(
        (y_of(&runtime, late) - 80.0).abs() < 1.0,
        "y = {}",
        y_of(&runtime, late)
    );
    assert!(eval::<i64>(&runtime, "script_state.state.floor_updates") > 80);
    let found = runtime
        .physics_engine()
        .query_point((200.0, 110.0), QueryOptions::default());
    assert_eq!(found, [floor]);

    // Hidden, it plays on
    runtime
        .scripting()
        .lua()
        .load(format!("set_visible('{}', false)", floor))
        .exec()
        .unwrap();
    assert_eq!(
        eval::<String>(
            &runtime,
            &format!(
                "tostring(is_visible('{}')) .. tostring(is_active('{}'))",
                floor, floor
            )
        ),
        "falsetrue"
    );
}

#[test]
fn test_inactive_entities_stand_still() {
    let mut scene = Scene::new("s").unwrap();
    let ids: Vec<Uuid> = [true, false]
        .iter()
        .map(|active| {
            let id = scene.create_entity("runner").unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            entity
                .set_or_create_attribute("animation", AttributeValue::String("0-3".into()))
                .unwrap();
            entity.active = *active;
            id
        })
        .collect();
    rust_2d_game_engine::render::advance_animations(&mut scene, 0.5);
    let time = |id: Uuid| scene.get_entity(id).unwrap().get_float("animation_time");
    assert!(time(ids[0]).is_some_and(|time| time > 0.0));
    assert!(time(ids[1]).is_none_or(|time| time == 0.0));
}

#[test]
fn test_entities_are_found_by_tag_and_name() {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let scene = manager.get_scene_mut(scene_id).unwrap();
    let mut make = |name: &str, tags: &[&str], active: bool| {
        let id = scene.create_entity(name).unwrap();
        let entity = scene.get_entity_mut(id).unwrap();
        for tag in tags {
            entity.add_tag(tag).unwrap();
        }
        entity.active = active;
        id
    };
    let bat = make("bat", &["enemy", "flying"], true);
    let slime = make("slime", &["enemy"], true);
    let coin = make("coin", &["pickup"], true);
    let ghost = make("bat", &["enemy"], false);
    let runtime = play(manager);
    let find = |options: &str| -> Vec<String> {
        eval(
            &runtime,
            &format!("find_entities('{}', {})", scene_id, options),
        )
    };
    let ids = |list: &[Uuid]| -> Vec<String> { list.iter().map(Uuid::to_string).collect() };
    assert_eq!(
        find("{tag = 'enemy'}"),
        ids(&[bat, slime]),
        "in the scene's order"
    );
    assert_eq!(
        find("{tag = 'enemy', inactive = true}"),
        ids(&[bat, slime, ghost])
    );
    assert_eq!(find("{name = 'bat'}"), ids(&[bat]));
    assert_eq!(find("{tag = 'enemy', name = 'slime'}"), ids(&[slime]));
    assert_eq!(find("{tag = 'boss'}"), Vec::<String>::new());
    assert_eq!(find("nil").len(), 4, "the camera, bat, slime and coin");

    let lua = runtime.scripting().lua();
    let results: String = lua
        .load(format!(
            r#"
            local id = "{coin}"
            return table.concat({{
                tostring(add_tag(id, "shiny")), tostring(add_tag(id, "shiny")),
                tostring(has_tag(id, "shiny")), table.concat(get_tags(id), ","),
                tostring(remove_tag(id, "pickup")), tostring(remove_tag(id, "pickup")),
                table.concat(get_tags(id), ","),
            }}, " ")
            "#
        ))
        .eval()
        .unwrap();
    assert_eq!(results, "true false true pickup,shiny true false shiny");
    for (code, expected) in [
        (format!("add_tag('{}', 'a,b')", coin), "commas"),
        (format!("add_tag('{}', ' a')", coin), "spaces"),
        (format!("add_tag('{}', '')", coin), "empty"),
        (
            format!("find_entities('{}', {{colour = 'red'}})", scene_id),
            "unknown or invalid option 'colour'",
        ),
    ] {
        let error: String = lua
            .load(format!(
                "return tostring(select(2, pcall(function() {} end)))",
                code
            ))
            .eval()
            .unwrap();
        assert!(error.contains(expected), "{}: {}", code, error);
    }
    assert!(validate_tag(&"x".repeat(65)).is_err());
}

#[test]
fn test_area_queries_find_bodies_nearest_first() {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let scene = manager.get_scene_mut(scene_id).unwrap();
    // Three 20 x 20 crates in a row, 100 apart, and a trigger zone
    let crates: Vec<Uuid> = (0..3)
        .map(|i| body(scene, "crate", (i as f32 * 100.0, 0.0), (20.0, 20.0), false))
        .collect();
    let zone = body(scene, "zone", (0.0, 50.0), (300.0, 20.0), false);
    {
        let entity = scene.get_entity_mut(zone).unwrap();
        entity
            .set_or_create_attribute("is_sensor", AttributeValue::Boolean(true))
            .unwrap();
    }
    scene
        .get_entity_mut(crates[2])
        .unwrap()
        .add_tag("loot")
        .unwrap();
    let mut runtime = play(manager);
    frames(&mut runtime, 1);
    let ids = |list: &[Uuid]| -> Vec<String> { list.iter().map(Uuid::to_string).collect() };
    let query = |code: &str| -> Vec<String> { eval(&runtime, code) };

    // Nearest to (210, 10) first: the crates at x = 200, 100, 0
    assert_eq!(
        query("query_circle(210, 10, 250)"),
        ids(&[crates[2], crates[1], crates[0]])
    );
    assert_eq!(query("query_circle(210, 10, 50)"), ids(&[crates[2]]));
    assert_eq!(query("query_point(110, 10)"), ids(&[crates[1]]));
    assert_eq!(query("query_point(150, 10)"), Vec::<String>::new());
    assert_eq!(
        query("query_rect(-10, -10, 140, 40)"),
        ids(&[crates[0], crates[1]])
    );
    // Options: trigger zones, leaving one out, a tag
    assert_eq!(query("query_point(10, 60)"), Vec::<String>::new());
    assert_eq!(query("query_point(10, 60, {sensors = true})"), ids(&[zone]));
    assert_eq!(
        query(&format!(
            "query_circle(210, 10, 250, {{exclude = '{}'}})",
            crates[2]
        )),
        ids(&[crates[1], crates[0]])
    );
    assert_eq!(
        query("query_circle(210, 10, 250, {tag = 'loot'})"),
        ids(&[crates[2]])
    );
    assert_eq!(
        query("query_circle(0, 0, -5)"),
        Vec::<String>::new(),
        "no radius: nothing"
    );
    assert_eq!(query("query_rect(0, 0, 0, 10)"), Vec::<String>::new());
    let error: String = eval(
        &runtime,
        "tostring(select(2, pcall(query_point, 0, 0, {near = true})))",
    );
    assert!(
        error.contains("unknown or invalid option 'near'"),
        "{}",
        error
    );
}

#[test]
fn test_scene_files_keep_hidden_inactive_and_tagged_entities() {
    let mut entity = Entity::new(Uuid::new_v4(), "door").unwrap();
    let json = serde_json::to_value(&entity).unwrap();
    for key in ["visible", "active", "tags"] {
        assert!(json.get(key).is_none(), "{} left out while default", key);
    }
    entity.visible = false;
    entity.active = false;
    entity.add_tag("door").unwrap();
    let json = serde_json::to_value(&entity).unwrap();
    assert_eq!(json["visible"], false);
    assert_eq!(json["active"], false);
    assert_eq!(json["tags"], serde_json::json!(["door"]));
    assert_eq!(serde_json::from_value::<Entity>(json).unwrap(), entity);
}

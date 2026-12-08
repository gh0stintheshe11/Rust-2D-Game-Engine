//! Parents and children: where children are in the world, how they move,
//! turn, show, collide and go with their parents, and what scripts do with
//! them.

mod common;

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::physics::{PhysicsEngine, QueryOptions};
use rust_2d_game_engine::render::{RenderEngine, camera_frame};
use rust_2d_game_engine::runtime::GameRuntime;
use rust_2d_game_engine::scene::{
    AttributeValue, Entity, MAX_HIERARCHY_DEPTH, PhysicsProperties, Scene, SceneManager,
    WorldTransform,
};
use tempfile::TempPath;
use uuid::Uuid;

fn script(source: &str) -> TempPath {
    let path = common::temp_file("rust2d_hierarchy_", ".lua");
    std::fs::write(&path, source).unwrap();
    path
}

fn png(width: u32, height: u32) -> TempPath {
    let path = common::temp_file("rust2d_hierarchy_", ".png");
    image::RgbaImage::new(width, height).save(&path).unwrap();
    path
}

/// An entity of `size` (its collider's), its top-left at `position`
/// relative to its parent.
fn sized(scene: &mut Scene, name: &str, position: (f32, f32), size: (f32, f32)) -> Uuid {
    let id = scene.create_entity(name).unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    entity.set_x(position.0).unwrap();
    entity.set_y(position.1).unwrap();
    for (attribute, value) in [("collider_width", size.0), ("collider_height", size.1)] {
        entity
            .set_or_create_attribute(attribute, AttributeValue::Float(value))
            .unwrap();
    }
    id
}

/// A physics body of `size` at `position`, relative to its parent.
fn body(
    scene: &mut Scene,
    name: &str,
    position: (f32, f32),
    size: (f32, f32),
    properties: PhysicsProperties,
) -> Uuid {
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

/// Put `child` under `parent` as it is: its x / y become relative to the
/// parent's (unlike `set_parent`, which keeps it where it is in the world).
fn attach(scene: &mut Scene, child: Uuid, parent: Uuid) {
    scene.attach(child, Some(parent)).unwrap();
}

fn set_rotation(scene: &mut Scene, id: Uuid, degrees: f32) {
    scene
        .get_entity_mut(id)
        .unwrap()
        .set_or_create_attribute("rotation", AttributeValue::Float(degrees))
        .unwrap();
}

fn world(scene: &Scene, id: Uuid) -> WorldTransform {
    scene.world_transform(id).unwrap()
}

fn assert_near(actual: WorldTransform, expected: (f32, f32, f32)) {
    let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
    assert!(
        close(actual.x, expected.0)
            && close(actual.y, expected.1)
            && close(actual.rotation, expected.2),
        "{:?} isn't ({}, {}) turned {}",
        actual,
        expected.0,
        expected.1,
        expected.2
    );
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

fn exec(runtime: &GameRuntime, code: &str) {
    runtime.scripting().lua().load(code).exec().unwrap();
}

fn error_of(runtime: &GameRuntime, code: &str) -> String {
    eval(
        runtime,
        &format!("tostring(select(2, pcall(function() {} end)))", code),
    )
}

/// The playing scene, one entity of it.
fn playing<R>(runtime: &GameRuntime, read: impl FnOnce(&Scene) -> R) -> R {
    let manager = runtime.get_scene_manager();
    read(manager.get_active_scene().unwrap())
}

#[test]
fn test_children_are_placed_turned_and_layered_by_their_parents() {
    let mut scene = Scene::new("s").unwrap();
    let parent = sized(&mut scene, "parent", (100.0, 100.0), (40.0, 20.0));
    let child = sized(&mut scene, "child", (40.0, 0.0), (10.0, 10.0));
    let grandchild = sized(&mut scene, "grandchild", (0.0, 10.0), (10.0, 10.0));
    attach(&mut scene, child, parent);
    attach(&mut scene, grandchild, child);
    for (id, z) in [(parent, 2.0), (child, 1.0), (grandchild, -0.5)] {
        scene.get_entity_mut(id).unwrap().set_z(z).unwrap();
    }

    // Moved along: positions and z add up
    assert_near(world(&scene, child), (140.0, 100.0, 0.0));
    assert_near(world(&scene, grandchild), (140.0, 110.0, 0.0));
    assert_eq!(world(&scene, grandchild).z, 2.5);

    // Turned a quarter: the child's middle turns around the parent's. The
    // parent's middle is (120, 110); the child's, 25 right and 5 up of it,
    // ends up 5 right and 25 down
    set_rotation(&mut scene, parent, 90.0);
    assert_near(world(&scene, child), (120.0, 130.0, 90.0));
    // The grandchild, 10 below the child, ends up 10 left of it
    assert_near(world(&scene, grandchild), (110.0, 130.0, 90.0));
    set_rotation(&mut scene, child, 45.0);
    assert_eq!(world(&scene, child).rotation, 135.0);

    // Placed in the world: the child's own x / y are set to get it there
    scene.set_world_position(grandchild, 50.0, 60.0).unwrap();
    assert_near(world(&scene, grandchild), (50.0, 60.0, 135.0));
    assert_eq!(
        world(&scene, parent),
        WorldTransform::local(scene.get_entity(parent).unwrap())
    );
}

#[test]
fn test_set_parent_keeps_entities_where_they_are_and_refuses_loops() {
    let mut scene = Scene::new("s").unwrap();
    let ship = sized(&mut scene, "ship", (100.0, 50.0), (60.0, 30.0));
    let rock = sized(&mut scene, "rock", (10.0, 10.0), (8.0, 8.0));
    let turret = sized(&mut scene, "turret", (150.0, 40.0), (12.0, 12.0));
    set_rotation(&mut scene, ship, 30.0);
    scene.get_entity_mut(turret).unwrap().set_z(3.0).unwrap();
    let before = world(&scene, turret);

    scene.set_parent(turret, Some(ship)).unwrap();
    let after = world(&scene, turret);
    assert_near(after, (before.x, before.y, before.rotation));
    assert!((after.z - before.z).abs() < 1e-6);
    let local = WorldTransform::local(scene.get_entity(turret).unwrap());
    assert_eq!(
        local.rotation, -30.0,
        "its own rotation makes up for the ship's"
    );
    // After its new parent, in the scene's order
    let order: Vec<Uuid> = scene.entities.keys().copied().collect();
    assert_eq!(&order[order.len() - 3..], [ship, turret, rock]);
    assert_eq!(scene.children(ship).collect::<Vec<_>>(), [turret]);

    // Made top-level again: still there
    scene.set_parent(turret, None).unwrap();
    assert_near(world(&scene, turret), (before.x, before.y, before.rotation));
    assert_eq!(scene.get_entity(turret).unwrap().parent, None);

    // What can't be
    scene.set_parent(turret, Some(ship)).unwrap();
    let error = |scene: &mut Scene, child, parent| scene.set_parent(child, parent).unwrap_err();
    assert!(error(&mut scene, ship, Some(ship)).contains("its own parent"));
    assert!(error(&mut scene, ship, Some(turret)).contains("can't be its parent"));
    assert!(error(&mut scene, ship, Some(Uuid::new_v4())).contains("not found"));
    let mut deepest = rock;
    for depth in 0..MAX_HIERARCHY_DEPTH {
        let next = scene.create_entity(&format!("link {}", depth)).unwrap();
        scene.set_parent(next, Some(deepest)).unwrap();
        deepest = next;
    }
    assert!(error(&mut scene, ship, Some(deepest)).contains("nest at most"));
}

#[test]
fn test_subtrees_are_deleted_copied_and_repaired_together() {
    let mut scene = Scene::new("s").unwrap();
    let names = ["a", "a1", "a2", "a1x", "b"];
    let ids: Vec<Uuid> = names
        .iter()
        .map(|name| scene.create_entity(name).unwrap())
        .collect();
    let (a, a1, a2, a1x, b) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
    for (child, parent) in [(a1, a), (a2, a), (a1x, a1)] {
        scene.set_parent(child, Some(parent)).unwrap();
    }
    assert_eq!(scene.subtree(a), [a, a1, a1x, a2]);
    assert!(scene.is_ancestor(a, a1x) && !scene.is_ancestor(a1x, a));

    // Copies, with new ids and their own parents; the copy of a sits with a
    let copies = scene.copy_subtree(a1);
    assert_eq!(copies.len(), 2);
    assert_eq!(copies[0].parent, Some(a));
    assert_eq!(copies[1].parent, Some(copies[0].id));
    let copy = copies[0].id;
    scene.insert_subtree(copies);
    assert_eq!(scene.subtree(a).len(), 6);
    assert_eq!(scene.children(a).collect::<Vec<_>>(), [a1, a2, copy]);

    // Detached: the first one top-level where it is in the world, what's
    // under it as it is
    scene
        .get_entity_mut(a)
        .unwrap()
        .set_position(100.0, 50.0, 2.0)
        .unwrap();
    scene
        .get_entity_mut(a1)
        .unwrap()
        .set_position(10.0, 5.0, 1.0)
        .unwrap();
    let detached = scene.detached_subtree_entities(a1);
    assert_eq!(detached.len(), 2, "a1 and a1x");
    let world = scene.world_transform(a1).unwrap();
    assert_eq!(detached[0].parent, None);
    assert_eq!(WorldTransform::local(&detached[0]), world);
    assert_eq!((world.x, world.y, world.z), (110.0, 55.0, 3.0));
    assert_eq!(detached[1].parent, Some(a1));
    assert_eq!(
        WorldTransform::local(&detached[1]),
        WorldTransform::local(scene.get_entity(a1x).unwrap())
    );

    // Ids the scene has already are left out, not moved
    let again = scene.subtree_entities(a2);
    scene.insert_subtree(again);
    assert_eq!(scene.subtree(a).len(), 6);

    // Deleted together; the camera can't go with them
    assert_eq!(scene.delete_entity(a1), Ok(true));
    assert!(scene.get_entity(a1x).is_err());
    let camera = scene.default_camera.unwrap();
    scene.set_parent(camera, Some(b)).unwrap();
    assert!(scene.delete_entity(b).unwrap_err().contains("camera"));
    assert!(scene.get_entity(b).is_ok());

    // A damaged file: a parent that isn't there and a loop become
    // top-level; children come right after their parents
    let mut damaged = Scene::new("damaged").unwrap();
    let x = damaged.create_entity("x").unwrap();
    let y = damaged.create_entity("y").unwrap();
    let z = damaged.create_entity("z").unwrap();
    let orphan = damaged.create_entity("orphan").unwrap();
    damaged.get_entity_mut(x).unwrap().parent = Some(z);
    damaged.get_entity_mut(y).unwrap().parent = Some(x);
    damaged.get_entity_mut(z).unwrap().parent = Some(y);
    damaged.get_entity_mut(orphan).unwrap().parent = Some(Uuid::new_v4());
    let problems = damaged.repair_hierarchy();
    assert_eq!(problems.len(), 2, "{:?}", problems);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("'orphan'") && p.contains("isn't in the scene"))
    );
    assert!(problems.iter().any(|p| p.contains("loop")));
    assert_eq!(damaged.get_entity(orphan).unwrap().parent, None);
    let order: Vec<Uuid> = damaged.entities.keys().copied().collect();
    let roots: Vec<Uuid> = order
        .iter()
        .filter(|id| damaged.get_entity(**id).unwrap().parent.is_none())
        .copied()
        .collect();
    assert_eq!(
        roots.len(),
        3,
        "the camera, the loop's new top and the orphan"
    );
    for (index, id) in order.iter().enumerate() {
        if let Some(parent) = damaged.get_entity(*id).unwrap().parent {
            let parent_index = order.iter().position(|other| *other == parent).unwrap();
            assert!(parent_index < index, "parents first");
        }
    }
}

#[test]
fn test_children_of_hidden_or_inactive_parents_are_too() {
    let image = png(8, 8);
    let mut scene = Scene::new("s").unwrap();
    let parent = scene.create_entity("parent").unwrap();
    let child = scene.create_entity("child").unwrap();
    for (id, x) in [(parent, 10.0), (child, 20.0)] {
        let entity = scene.get_entity_mut(id).unwrap();
        entity.add_image(image.to_path_buf()).unwrap();
        entity.set_x(x).unwrap();
    }
    scene.set_parent(child, Some(parent)).unwrap();
    let mut render = RenderEngine::new();
    render.update_viewport_size(800.0, 600.0);
    let drawn = |render: &mut RenderEngine, scene: &Scene| {
        let queue = render.render(scene);
        queue
            .iter()
            .map(|entry| (entry.entity_id, entry.screen_pos))
            .collect::<Vec<_>>()
    };
    // Drawn where its parent takes it, over it
    assert_eq!(
        drawn(&mut render, &scene),
        [(parent, (10.0, 0.0)), (child, (20.0, 0.0))]
    );

    scene.get_entity_mut(parent).unwrap().visible = false;
    let child_entity = scene.get_entity(child).unwrap();
    assert!(!scene.is_visible(child_entity) && scene.is_active(child_entity));
    assert!(drawn(&mut render, &scene).is_empty());
    scene.get_entity_mut(parent).unwrap().visible = true;
    scene.get_entity_mut(parent).unwrap().active = false;
    let child_entity = scene.get_entity(child).unwrap();
    assert!(!scene.is_active(child_entity) && !scene.is_visible(child_entity));
    assert!(drawn(&mut render, &scene).is_empty());
}

#[test]
fn test_scene_files_keep_parents() {
    let mut entity = Entity::new(Uuid::new_v4(), "hat").unwrap();
    let json = serde_json::to_value(&entity).unwrap();
    assert!(json.get("parent").is_none(), "left out when top-level");
    let parent = Uuid::new_v4();
    entity.parent = Some(parent);
    let json = serde_json::to_value(&entity).unwrap();
    assert_eq!(json["parent"], parent.to_string());
    assert_eq!(serde_json::from_value::<Entity>(json).unwrap(), entity);
}

#[test]
fn test_fixed_and_kinematic_children_are_carried_and_dynamic_ones_fall() {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let scene = manager.get_scene_mut(scene_id).unwrap();
    let kinematic = || {
        let mut properties = PhysicsProperties {
            is_movable: true,
            ..Default::default()
        };
        properties.has_collision = true;
        properties
    };
    // A platform moving right, with a spike on it, a block sliding along
    // it, and a crate falling beside it
    let platform = body(scene, "platform", (0.0, 300.0), (100.0, 20.0), kinematic());
    scene
        .get_entity_mut(platform)
        .unwrap()
        .set_or_create_attribute("is_kinematic", AttributeValue::Boolean(true))
        .unwrap();
    let spike = body(
        scene,
        "spike",
        (10.0, -10.0),
        (10.0, 10.0),
        PhysicsProperties::default(),
    );
    let slider = body(scene, "slider", (50.0, -10.0), (10.0, 10.0), kinematic());
    scene
        .get_entity_mut(slider)
        .unwrap()
        .set_or_create_attribute("is_kinematic", AttributeValue::Boolean(true))
        .unwrap();
    let falling = PhysicsProperties {
        is_movable: true,
        affected_by_gravity: true,
        ..Default::default()
    };
    let crate_id = body(scene, "crate", (-50.0, -100.0), (10.0, 10.0), falling);
    for child in [spike, slider, crate_id] {
        attach(scene, child, platform);
    }
    let mut runtime = play(manager);
    exec(
        &runtime,
        &format!(
            "set_gravity(0, 1000) set_velocity('{}', 60, 0) set_velocity('{}', 0, -30)",
            platform, slider
        ),
    );
    let velocity: Vec<f32> = eval(&runtime, &format!("{{get_velocity('{}')}}", slider));
    assert_eq!(velocity, [0.0, -30.0], "relative to its parent");
    frames(&mut runtime, 60);

    let found_at = |runtime: &GameRuntime, point: (f32, f32)| {
        runtime
            .physics_engine()
            .query_point(point, QueryOptions::default())
    };
    // A second later the platform is 60 to the right: the spike with it,
    // its own x / y unchanged
    let spike_world = playing(&runtime, |scene| world(scene, spike));
    assert!((spike_world.x - 70.0).abs() < 1.5, "{:?}", spike_world);
    assert_eq!(found_at(&runtime, (75.0, 295.0)), [spike]);
    assert!(found_at(&runtime, (15.0, 295.0)).is_empty());
    let spike_local = playing(&runtime, |scene| {
        WorldTransform::local(scene.get_entity(spike).unwrap())
    });
    assert_eq!((spike_local.x, spike_local.y), (10.0, -10.0));

    // The slider rose 30 relative to the platform, and went along with it
    let slider_local = playing(&runtime, |scene| {
        WorldTransform::local(scene.get_entity(slider).unwrap())
    });
    assert!((slider_local.y - -40.0).abs() < 1.0, "{:?}", slider_local);
    assert!((slider_local.x - 50.0).abs() < 1e-3);
    assert_eq!(found_at(&runtime, (115.0, 265.0)).len(), 1);

    // The crate fell in the world, not along with the platform; its own x
    // / y say where it is from the platform
    let (crate_world, crate_local) = playing(&runtime, |scene| {
        (
            world(scene, crate_id),
            WorldTransform::local(scene.get_entity(crate_id).unwrap()),
        )
    });
    assert!((crate_world.x - -50.0).abs() < 0.5, "{:?}", crate_world);
    assert!(crate_world.y > 400.0, "fell: {:?}", crate_world);
    assert!(
        (crate_local.x - (-50.0 - 60.0)).abs() < 1.5,
        "{:?}",
        crate_local
    );
}

#[test]
fn test_scripts_put_entities_under_others_and_place_them_in_the_world() {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let scene = manager.get_scene_mut(scene_id).unwrap();
    let player = sized(scene, "player", (100.0, 100.0), (20.0, 40.0));
    let sword = sized(scene, "sword", (300.0, 120.0), (4.0, 20.0));
    let wall = body(
        scene,
        "wall",
        (500.0, 0.0),
        (10.0, 10.0),
        PhysicsProperties::default(),
    );
    let mut runtime = play(manager);
    let id = |id: Uuid| id.to_string();

    // Picked up: it stays where it is, and comes along from then on
    exec(&runtime, &format!("set_parent('{}', '{}')", sword, player));
    assert_eq!(
        eval::<String>(&runtime, &format!("get_parent('{}')", sword)),
        id(player)
    );
    assert_eq!(
        eval::<Vec<String>>(&runtime, &format!("get_children('{}')", player)),
        [id(sword)]
    );
    let position: Vec<f32> = eval(&runtime, &format!("{{get_world_position('{}')}}", sword));
    assert_eq!(position, [300.0, 120.0]);
    assert_eq!(
        eval::<f32>(
            &runtime,
            &format!("get_attribute('{}', '{}', 'x')", scene_id, sword)
        ),
        200.0,
        "its own x is relative to the player"
    );
    exec(
        &runtime,
        &format!("set_position('{}', '{}', 150, 0)", scene_id, player),
    );
    let position: Vec<f32> = eval(&runtime, &format!("{{get_world_position('{}')}}", sword));
    assert_eq!(position, [350.0, 20.0]);

    // Placed in the world
    exec(
        &runtime,
        &format!("set_world_position('{}', 160, 10)", sword),
    );
    let position: Vec<f32> = eval(&runtime, &format!("{{get_world_position('{}')}}", sword));
    assert_eq!(position, [160.0, 10.0]);
    // A body placed in the world goes there (queries see it after a step)
    exec(
        &runtime,
        &format!("set_world_position('{}', 600, 50)", wall),
    );
    frames(&mut runtime, 1);
    assert_eq!(
        runtime
            .physics_engine()
            .query_point((605.0, 55.0), QueryOptions::default()),
        [wall]
    );

    // Dropped: top-level again, still there
    exec(&runtime, &format!("set_parent('{}', nil)", sword));
    assert_eq!(
        eval::<Option<String>>(&runtime, &format!("get_parent('{}')", sword)),
        None
    );
    let position: Vec<f32> = eval(&runtime, &format!("{{get_world_position('{}')}}", sword));
    assert_eq!(position, [160.0, 10.0]);

    let loop_error = error_of(
        &runtime,
        &format!(
            "set_parent('{}', '{}') set_parent('{}', '{}')",
            sword, player, player, sword
        ),
    );
    assert!(
        loop_error.contains("set_parent:") && loop_error.contains("can't be its parent"),
        "{}",
        loop_error
    );
    let missing = error_of(
        &runtime,
        &format!("set_parent('{}', '{}')", sword, Uuid::new_v4()),
    );
    assert!(
        missing.contains("isn't in the playing scene"),
        "{}",
        missing
    );
    let infinite = error_of(
        &runtime,
        &format!("set_world_position('{}', 0/0, 0)", sword),
    );
    assert!(infinite.contains("must be finite"), "{}", infinite);

    // Turned with the player
    exec(
        &runtime,
        &format!(
            "create_attribute_float('{}', '{}', 'rotation', 90)",
            scene_id, player
        ),
    );
    assert_eq!(
        eval::<f32>(&runtime, &format!("get_world_rotation('{}')", sword)),
        90.0
    );
}

#[test]
fn test_a_camera_under_the_player_follows_it() {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let scene = manager.get_scene_mut(scene_id).unwrap();
    let player = scene.create_entity("player").unwrap();
    let camera = scene.default_camera.unwrap();
    scene.set_parent(camera, Some(player)).unwrap();
    // The camera's x / y are its frame's middle: 400 x 300 around the player
    scene.get_entity_mut(camera).unwrap().set_x(0.0).unwrap();
    scene.get_entity_mut(camera).unwrap().set_y(0.0).unwrap();
    scene.get_entity_mut(player).unwrap().set_x(1000.0).unwrap();
    let frame = camera_frame(scene).unwrap();
    assert_eq!(frame.world_min, (600.0, -300.0));
}

#[test]
fn test_spawn_and_remove_take_everything_under_an_entity() {
    let log = script(
        r#"
        function init(scene_id, entity_id)
            self.name = get_entity_name(scene_id, entity_id)
        end
        function update(scene_id, entity_id)
            local state = script_state.state
            state.updates = state.updates or {}
            state.updates[self.name] = (state.updates[self.name] or 0) + 1
        end
        function on_destroy(scene_id, entity_id)
            local state = script_state.state
            state.gone = (state.gone or "") .. self.name .. ";"
        end
        "#,
    );
    let mut manager = SceneManager::new();
    let main = manager.create_scene("main").unwrap();
    let prefabs = manager.create_scene("prefabs").unwrap();
    manager.set_active_scene(main).unwrap();
    let library = manager.get_scene_mut(prefabs).unwrap();
    let tank = sized(library, "tank", (0.0, 0.0), (40.0, 20.0));
    let turret = sized(library, "turret", (10.0, -10.0), (20.0, 10.0));
    let barrel = sized(library, "barrel", (20.0, 0.0), (20.0, 4.0));
    attach(library, turret, tank);
    attach(library, barrel, turret);
    for id in [tank, turret, barrel] {
        library
            .get_entity_mut(id)
            .unwrap()
            .add_script(log.to_path_buf())
            .unwrap();
    }
    let mut runtime = play(manager);

    let spawned: String = eval(
        &runtime,
        &format!("spawn('{}', 'prefabs/tank', 500, 200)", main),
    );
    let spawned = Uuid::parse_str(&spawned).unwrap();
    let copies = playing(&runtime, |scene| scene.subtree(spawned));
    assert_eq!(copies.len(), 3, "the tank, its turret and its barrel");
    let barrel_copy = copies[2];
    let barrel_world = playing(&runtime, |scene| world(scene, barrel_copy));
    assert_near(barrel_world, (530.0, 190.0, 0.0));
    frames(&mut runtime, 2);
    let updates: i64 = eval(&runtime, "script_state.state.updates.barrel");
    assert_eq!(updates, 2, "the copies' scripts run");

    // Set aside with the tank: the barrel's scripts wait too
    exec(&runtime, &format!("set_active('{}', false)", spawned));
    assert!(!eval::<bool>(
        &runtime,
        &format!("is_active('{}')", barrel_copy)
    ));
    assert!(!eval::<bool>(
        &runtime,
        &format!("is_visible('{}')", barrel_copy)
    ));
    frames(&mut runtime, 2);
    assert_eq!(
        eval::<i64>(&runtime, "script_state.state.updates.barrel"),
        2
    );
    exec(&runtime, &format!("set_active('{}', true)", spawned));

    // Removed together, parents' on_destroy first
    let removed: bool = eval(
        &runtime,
        &format!("remove_entity('{}', '{}')", main, spawned),
    );
    assert!(removed);
    assert_eq!(
        eval::<String>(&runtime, "script_state.state.gone"),
        "tank;turret;barrel;"
    );
    assert!(playing(&runtime, |scene| copies
        .iter()
        .all(|id| scene.get_entity(*id).is_err())));
}

#[test]
fn test_spawned_copies_join_among_themselves() {
    let mut manager = SceneManager::new();
    let main = manager.create_scene("main").unwrap();
    let prefabs = manager.create_scene("prefabs").unwrap();
    manager.set_active_scene(main).unwrap();
    let library = manager.get_scene_mut(prefabs).unwrap();
    let moving = PhysicsProperties {
        is_movable: true,
        has_collision: true,
        can_rotate: true,
        ..Default::default()
    };
    // A cart with a wheel under it, hinged to "cart"
    let cart = body(library, "cart", (0.0, 0.0), (60.0, 20.0), moving.clone());
    let wheel = body(library, "wheel", (20.0, 20.0), (20.0, 20.0), moving);
    attach(library, wheel, cart);
    let entity = library.get_entity_mut(wheel).unwrap();
    for (name, value) in [("joint", "hinge"), ("joint_to", "cart")] {
        entity
            .set_or_create_attribute(name, AttributeValue::String(value.to_string()))
            .unwrap();
    }
    let mut runtime = play(manager);

    let mut wheels = Vec::new();
    for x in [100.0, 400.0] {
        let copy: String = eval(
            &runtime,
            &format!("spawn('{}', 'prefabs/cart', {}, 100)", main, x),
        );
        let copy = Uuid::parse_str(&copy).unwrap();
        let wheel = playing(&runtime, |scene| scene.subtree(copy)[1]);
        let joint: Option<u64> = eval(&runtime, &format!("get_joint('{}')", wheel));
        let ends = runtime.physics_engine().joint_ends(joint.unwrap()).unwrap();
        // Hinged at its middle, under its own cart's
        for end in ends {
            assert!(
                (end.0 - (x + 30.0)).abs() < 0.01 && (end.1 - 130.0).abs() < 0.01,
                "{:?}",
                ends
            );
        }
        wheels.push((copy, wheel));
    }
    // Pushed, the first cart takes its wheel along, not the other's
    exec(
        &runtime,
        &format!("set_velocity('{}', 120, 0)", wheels[0].0),
    );
    frames(&mut runtime, 30);
    let wheel_x = |wheel| playing(&runtime, |scene| world(scene, wheel).x);
    assert!(wheel_x(wheels[0].1) > 140.0, "{}", wheel_x(wheels[0].1));
    assert!((wheel_x(wheels[1].1) - 420.0).abs() < 0.5);
}

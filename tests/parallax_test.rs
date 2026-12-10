//! Parallax layers, which move across the screen less (far away) or more (in
//! front) than the scene as the camera moves, and sprites repeated side by
//! side across the view.

mod common;

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::render::{
    MAX_REPEATS, RenderEngine, RenderQueueEntry, camera_frame, game_view,
};
use rust_2d_game_engine::runtime::{CameraMode, GameRuntime};
use rust_2d_game_engine::scene::{AttributeValue, Scene, SceneManager};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const VIEW: (f32, f32) = (960.0, 540.0);

/// A `width` x `height` PNG named `name` in `dir`.
fn png(dir: &Path, name: &str, width: u32, height: u32) -> PathBuf {
    let path = dir.join(name);
    image::RgbaImage::new(width, height).save(&path).unwrap();
    path
}

/// A sprite of `image` at `position`, with these attributes.
fn sprite(
    scene: &mut Scene,
    name: &str,
    image: &Path,
    position: (f32, f32, f32),
    attributes: &[(&str, AttributeValue)],
) -> Uuid {
    let id = scene.create_entity(name).unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    entity.add_image(image.to_path_buf()).unwrap();
    entity
        .set_position(position.0, position.1, position.2)
        .unwrap();
    for (name, value) in attributes {
        entity.set_or_create_attribute(name, value.clone()).unwrap();
    }
    id
}

/// Make `parent` the parent of `child`, which goes to `local` from it.
fn adopt(scene: &mut Scene, child: Uuid, parent: Uuid, local: (f32, f32)) {
    scene.set_parent(child, Some(parent)).unwrap();
    let child = scene.get_entity_mut(child).unwrap();
    child.set_x(local.0).unwrap();
    child.set_y(local.1).unwrap();
}

/// Move the scene's camera so its frame's top-left corner is at `corner`.
fn move_camera(scene: &mut Scene, corner: (f32, f32)) {
    let camera = scene.default_camera.unwrap();
    let camera = scene.get_entity_mut(camera).unwrap();
    camera.set_x(corner.0 + VIEW.0 / 2.0).unwrap();
    camera.set_y(corner.1 + VIEW.1 / 2.0).unwrap();
}

/// A scene whose camera's frame is the view, its top-left corner at the
/// world's origin.
fn scene() -> Scene {
    let mut scene = Scene::new("parallax").unwrap();
    let camera = scene.default_camera.unwrap();
    scene
        .get_entity_mut(camera)
        .unwrap()
        .set_camera_size(VIEW.0, VIEW.1)
        .unwrap();
    move_camera(&mut scene, (0.0, 0.0));
    scene
}

/// The scene's render queue, seen through its camera in a viewport of the
/// view's size.
fn render(renderer: &mut RenderEngine, scene: &Scene) -> Vec<RenderQueueEntry> {
    renderer.update_viewport_size(VIEW.0, VIEW.1);
    renderer.camera = game_view(scene, VIEW).unwrap().camera;
    renderer.render(scene)
}

fn entry(queue: &[RenderQueueEntry], id: Uuid) -> &RenderQueueEntry {
    queue
        .iter()
        .find(|entry| entry.entity_id == id)
        .expect("drawn")
}

#[test]
fn test_parallax_layers_move_less_or_more_than_the_scene() {
    let dir = common::temp_folder("rust2d_parallax_");
    let image = png(dir.path(), "box.png", 20, 10);
    let mut scene = scene();
    let ground = sprite(&mut scene, "ground", &image, (300.0, 300.0, 0.0), &[]);
    let sky = sprite(
        &mut scene,
        "sky",
        &image,
        (0.0, 0.0, -3.0),
        &[("parallax", AttributeValue::Float(0.0))],
    );
    let hills = sprite(
        &mut scene,
        "hills",
        &image,
        (100.0, 200.0, -2.0),
        &[("parallax", AttributeValue::Vector2(0.5, 0.5))],
    );
    // Children move with their layer, unless they have a parallax of
    // their own
    let tree = sprite(&mut scene, "tree", &image, (0.0, 0.0, 0.0), &[]);
    adopt(&mut scene, tree, hills, (10.0, -20.0));
    let post = sprite(
        &mut scene,
        "post",
        &image,
        (0.0, 0.0, 0.0),
        &[("parallax", AttributeValue::Integer(1))],
    );
    adopt(&mut scene, post, hills, (240.0, 0.0));
    let bush = sprite(
        &mut scene,
        "bush",
        &image,
        (600.0, 400.0, 1.0),
        &[("parallax", AttributeValue::Vector2(1.5, 1.0))],
    );

    let mut renderer = RenderEngine::new();
    renderer.set_parallax_origin(camera_frame(&scene).map(|frame| frame.world_min));
    // Where the scene placed the camera, everything is where it's placed
    let queue = render(&mut renderer, &scene);
    assert_eq!(entry(&queue, hills).screen_pos, (100.0, 200.0));
    assert_eq!(entry(&queue, tree).screen_pos, (110.0, 180.0));
    assert_eq!(entry(&queue, bush).screen_pos, (600.0, 400.0));

    // The camera 200 right and 100 down: the scene moves as far the other
    // way, the layers as far as their parallax says
    move_camera(&mut scene, (200.0, 100.0));
    let queue = render(&mut renderer, &scene);
    assert_eq!(entry(&queue, ground).screen_pos, (100.0, 200.0));
    assert_eq!(entry(&queue, sky).screen_pos, (0.0, 0.0), "stays put");
    assert_eq!(entry(&queue, hills).screen_pos, (0.0, 150.0), "half as far");
    assert_eq!(
        entry(&queue, tree).screen_pos,
        (10.0, 130.0),
        "with its layer"
    );
    assert_eq!(
        entry(&queue, post).screen_pos,
        (340.0 - 200.0, 200.0 - 100.0),
        "a parallax of its own"
    );
    assert_eq!(
        entry(&queue, bush).screen_pos,
        (600.0 - 300.0, 400.0 - 100.0),
        "farther across, as far down"
    );
    // Physics and scripts see where they're placed
    assert_eq!(scene.world_transform(hills).unwrap().x, 100.0);

    // A layer the camera left behind isn't drawn; one it came to is
    let far = sprite(
        &mut scene,
        "far",
        &image,
        (1000.0, 0.0, 0.0),
        &[("parallax", AttributeValue::Float(0.1))],
    );
    move_camera(&mut scene, (1000.0, 0.0));
    let queue = render(&mut renderer, &scene);
    assert_eq!(entry(&queue, far).screen_pos, (900.0, 0.0));
    assert!(!queue.iter().any(|entry| entry.entity_id == ground));

    // Without an origin (the editor's view), all are where they're placed
    renderer.set_parallax_origin(None);
    let queue = render(&mut renderer, &scene);
    assert_eq!(entry(&queue, far).screen_pos, (0.0, 0.0));
    assert!(!queue.iter().any(|entry| entry.entity_id == hills));
}

#[test]
fn test_repeated_sprites_fill_the_view() {
    let dir = common::temp_folder("rust2d_parallax_");
    let image = png(dir.path(), "strip.png", 100, 50);
    let mut scene = scene();
    let strip = sprite(
        &mut scene,
        "strip",
        &image,
        (30.0, 400.0, 0.0),
        &[
            ("repeat_x", AttributeValue::Boolean(true)),
            // Repeated sprites aren't turned
            ("rotation", AttributeValue::Float(45.0)),
        ],
    );
    let column = sprite(
        &mut scene,
        "column",
        &image,
        (500.0, 1000.0, 0.0),
        &[("repeat_y", AttributeValue::Boolean(true))],
    );
    let gone = sprite(
        &mut scene,
        "gone",
        &image,
        (0.0, 2000.0, 0.0),
        &[("repeat_x", AttributeValue::Boolean(true))],
    );
    let floor = sprite(
        &mut scene,
        "floor",
        &image,
        (0.0, 0.0, -1.0),
        &[
            ("repeat_x", AttributeValue::Boolean(true)),
            ("repeat_y", AttributeValue::Boolean(true)),
            ("tint", AttributeValue::String("#ff000080".to_string())),
        ],
    );
    let mut renderer = RenderEngine::new();
    let queue = render(&mut renderer, &scene);

    // Its own copy is the entry's (what the editor selects), the others
    // side by side from one edge of the view to the other
    let strip = entry(&queue, strip);
    assert_eq!(strip.screen_pos, (30.0, 400.0));
    assert_eq!(strip.screen_size, (100.0, 50.0));
    assert_eq!(strip.rotation, 0.0);
    let quads = strip.quads.as_ref().unwrap();
    let lefts: Vec<f32> = quads.iter().map(|quad| quad.rect.min.x).collect();
    let expected: Vec<f32> = (-1..=9).map(|copy| 30.0 + copy as f32 * 100.0).collect();
    assert_eq!(lefts, expected);
    assert!(quads.iter().all(|quad| quad.rect.min.y == 400.0));

    let column = entry(&queue, column).quads.as_ref().unwrap();
    assert_eq!(column.first().unwrap().rect.min.y, 0.0);
    assert!(column.last().unwrap().rect.max.y >= VIEW.1);
    assert!(column.iter().all(|quad| quad.rect.min.x == 500.0));
    assert!(
        !queue.iter().any(|entry| entry.entity_id == gone),
        "below the view"
    );
    let floor = entry(&queue, floor).quads.as_ref().unwrap();
    assert_eq!(floor.len(), 10 * 11, "a grid over the view");
    assert!(
        floor
            .iter()
            .all(|quad| quad.color == egui::Color32::from_rgba_unmultiplied(255, 0, 0, 128))
    );

    // Painted, every copy is drawn
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let effects = Default::default();
        renderer.paint_scene(
            ui.painter(),
            &rust_2d_game_engine::render::SceneDraw {
                queue: &queue,
                origin: egui::Pos2::ZERO,
                clip: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(VIEW.0, VIEW.1)),
                effects: &effects,
                frame_scale: 1.0,
                time: 0.0,
            },
        );
    });
    output.textures_delta.clear();
    let vertices: usize = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) => Some(mesh.vertices.len()),
            _ => None,
        })
        .sum();
    let copies: usize = queue
        .iter()
        .map(|entry| entry.quads.as_ref().map_or(1, Vec::len))
        .sum();
    assert_eq!(vertices, copies * 4);
}

#[test]
fn test_a_repeated_parallax_layer_never_runs_out() {
    let dir = common::temp_folder("rust2d_parallax_");
    let image = png(dir.path(), "hills.png", 300, 100);
    let mut scene = scene();
    let hills = sprite(
        &mut scene,
        "hills",
        &image,
        (0.0, 300.0, 0.0),
        &[
            ("parallax", AttributeValue::Float(0.5)),
            ("repeat_x", AttributeValue::Boolean(true)),
        ],
    );
    let mut renderer = RenderEngine::new();
    renderer.set_parallax_origin(Some((0.0, 0.0)));
    for corner in [0.0, 1234.5, 98765.0, -5000.0] {
        move_camera(&mut scene, (corner, 0.0));
        let queue = render(&mut renderer, &scene);
        let quads = entry(&queue, hills).quads.as_ref().unwrap();
        let (left, right) = (
            quads.first().unwrap().rect.min.x,
            quads.last().unwrap().rect.max.x,
        );
        assert!(left <= 0.0 && left > -300.0, "{} at {}", left, corner);
        assert!(right >= VIEW.0 && right < VIEW.0 + 300.0, "{}", right);
        // Half as far as the camera: its own copy is at -corner / 2
        assert!(
            (entry(&queue, hills).screen_pos.0 + corner / 2.0).abs() < 0.01,
            "{:?}",
            entry(&queue, hills).screen_pos
        );
    }

    // A tiny image over the view: at most MAX_REPEATS copies
    let dot = png(dir.path(), "dot.png", 1, 1);
    let speck = sprite(
        &mut scene,
        "speck",
        &dot,
        (0.0, 0.0, 0.0),
        &[
            ("repeat_x", AttributeValue::Boolean(true)),
            ("repeat_y", AttributeValue::Boolean(true)),
        ],
    );
    let queue = render(&mut renderer, &scene);
    let count = entry(&queue, speck).quads.as_ref().unwrap().len();
    assert!(count as i64 <= MAX_REPEATS, "{}", count);
}

/// The left edges of the meshes painted, lowest first: a sprite's each.
fn painted_lefts(runtime: &mut GameRuntime, ctx: &egui::Context) -> Vec<f32> {
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(VIEW.0, VIEW.1));
    let input = egui::RawInput {
        screen_rect: Some(viewport),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| runtime.paint(ui, viewport));
    output.textures_delta.clear();
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) => Some(
                mesh.vertices
                    .iter()
                    .map(|vertex| vertex.pos.x)
                    .fold(f32::INFINITY, f32::min),
            ),
            _ => None,
        })
        .collect()
}

#[test]
fn test_the_game_moves_layers_from_where_the_scene_placed_its_camera() {
    let dir = common::temp_folder("rust2d_parallax_");
    let mut manager = SceneManager::new();
    let id = manager.create_scene("level").unwrap();
    let scene = manager.get_scene_mut(id).unwrap();
    let camera = scene.default_camera.unwrap();
    scene
        .get_entity_mut(camera)
        .unwrap()
        .set_camera_size(VIEW.0, VIEW.1)
        .unwrap();
    // Placed with its frame's corner at (500, 0)
    move_camera(scene, (500.0, 0.0));
    let images = ["sky.png", "hills.png", "ground.png"].map(|name| png(dir.path(), name, 20, 20));
    sprite(
        scene,
        "sky",
        &images[0],
        (500.0, 0.0, -2.0),
        &[("parallax", AttributeValue::Float(0.0))],
    );
    sprite(
        scene,
        "hills",
        &images[1],
        (650.0, 100.0, -1.0),
        &[("parallax", AttributeValue::Float(0.5))],
    );
    sprite(scene, "ground", &images[2], (800.0, 200.0, 0.0), &[]);
    manager.set_active_scene(id).unwrap();
    let mut runtime = GameRuntime::new(
        manager,
        PhysicsEngine::new(),
        RenderEngine::new(),
        InputHandler::new(),
        AudioEngine::new(),
        60,
    );
    runtime.set_camera_mode(CameraMode::Game);
    runtime.run().unwrap();
    let ctx = egui::Context::default();
    assert_eq!(painted_lefts(&mut runtime, &ctx), [0.0, 150.0, 300.0]);

    // The camera 200 to the right
    runtime
        .set_entity_attribute(camera, "x", AttributeValue::Float(700.0 + VIEW.0 / 2.0))
        .unwrap();
    assert_eq!(painted_lefts(&mut runtime, &ctx), [0.0, 50.0, 100.0]);
    runtime.reset();
}

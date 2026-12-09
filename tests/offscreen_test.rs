//! Games drawn offscreen as a window shows them: egui-wgpu draws the frame,
//! the GPU renderer's paint callback included. Skipped without a GPU (most
//! CI runners). With `SCREENSHOT_DIR` set, the frames are saved there as
//! PNG files to look at.

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::render::RenderEngine;
use rust_2d_game_engine::render::offscreen::Offscreen;
use rust_2d_game_engine::runtime::GameRuntime;
use rust_2d_game_engine::scene::{AttributeValue, SceneManager};
use std::path::Path;
use uuid::Uuid;

/// The window: 800 x 600 points, one pixel each.
const SIZE: [u32; 2] = [800, 600];

fn offscreen() -> Option<Offscreen> {
    let offscreen = Offscreen::new();
    match &offscreen {
        Some(offscreen) => eprintln!("Offscreen frames on {}", offscreen.adapter),
        None => eprintln!("No GPU adapter: offscreen frames aren't drawn here"),
    }
    offscreen
}

/// A 400 x 300 world seen whole (camera frame pixels are world units),
/// twice as big in the window; `scene` adds to it.
fn game(
    dir: &Path,
    scene: impl FnOnce(&mut rust_2d_game_engine::scene::Scene, &Path),
) -> GameRuntime {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("main").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let scene_ref = manager.get_scene_mut(scene_id).unwrap();
    let camera = scene_ref.default_camera.unwrap();
    let camera = scene_ref.get_entity_mut(camera).unwrap();
    camera.set_position(200.0, 150.0, 0.0).unwrap();
    camera.set_camera_size(400.0, 300.0).unwrap();
    scene(scene_ref, dir);
    let mut runtime = GameRuntime::new(
        manager,
        PhysicsEngine::new(),
        RenderEngine::new(),
        InputHandler::new(),
        AudioEngine::offline(
            std::num::NonZero::new(44_100).unwrap(),
            std::num::NonZero::new(2).unwrap(),
        )
        .0,
        60,
    );
    runtime.run().unwrap();
    runtime
}

/// A `size` world units square of one color, its top-left corner at `at`.
fn square(
    scene: &mut rust_2d_game_engine::scene::Scene,
    dir: &Path,
    name: &str,
    color: [u8; 4],
    at: (f32, f32),
    size: f32,
) -> Uuid {
    let image = dir.join(format!("{}.png", name));
    image::RgbaImage::from_pixel(4, 4, image::Rgba(color))
        .save(&image)
        .unwrap();
    let id = scene.create_entity(name).unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    entity.add_image(image).unwrap();
    entity.set_position(at.0, at.1, 0.0).unwrap();
    entity
        .set_or_create_attribute("scale", AttributeValue::Vector2(size / 4.0, size / 4.0))
        .unwrap();
    id
}

/// Draw the game's frames into the window offscreen (two: the first
/// uploads the fonts), saving the last as `name` when asked to.
fn shoot(offscreen: &mut Offscreen, runtime: &mut GameRuntime, name: &str) -> image::RgbaImage {
    runtime.set_gpu(Some(offscreen.target()));
    let ctx = egui::Context::default();
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let mut image = None;
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(window),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            runtime.update(&ctx, ui, window);
        });
        image = Some(offscreen.draw(&ctx, output, SIZE));
    }
    let image = image.unwrap();
    if let Some(dir) = std::env::var_os("SCREENSHOT_DIR") {
        image
            .save(Path::new(&dir).join(format!("{}.png", name)))
            .unwrap();
    }
    image
}

fn near(actual: &image::Rgba<u8>, expected: [u8; 3], tolerance: i32) -> bool {
    actual.0[..3]
        .iter()
        .zip(expected)
        .all(|(a, e)| (*a as i32 - e as i32).abs() <= tolerance)
}

#[test]
fn test_games_draw_through_egui_wgpu() {
    let Some(mut offscreen) = offscreen() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    // A red square, half covered by green light added over it; and a blue
    // square the script draws over the game, in the corner
    let script = dir.path().join("hud.lua");
    std::fs::write(
        &script,
        r##"function update(scene_id, entity_id) draw_rect(0, 0, 40, 40, {color = "#0000ff"}) end"##,
    )
    .unwrap();
    let mut runtime = game(dir.path(), |scene, dir| {
        let red = square(scene, dir, "red", [255, 0, 0, 255], (100.0, 100.0), 100.0);
        scene
            .get_entity_mut(red)
            .unwrap()
            .set_script(script)
            .unwrap();
        let green = square(scene, dir, "green", [0, 128, 0, 255], (150.0, 100.0), 100.0);
        let green = scene.get_entity_mut(green).unwrap();
        green.set_z(1.0).unwrap();
        green
            .set_or_create_attribute("blend", AttributeValue::String("add".into()))
            .unwrap();
    });
    let frame = shoot(&mut offscreen, &mut runtime, "blend");
    // World (x, y) is at window (2x, 2y)
    let at = |x: f32, y: f32| frame.get_pixel((2.0 * x) as u32, (2.0 * y) as u32);
    assert!(
        near(at(120.0, 150.0), [255, 0, 0], 3),
        "red: {:?}",
        at(120.0, 150.0)
    );
    assert!(
        near(at(175.0, 150.0), [255, 128, 0], 3),
        "red and green: {:?}",
        at(175.0, 150.0)
    );
    assert!(
        near(at(225.0, 150.0), [0, 128, 0], 3),
        "green alone: {:?}",
        at(225.0, 150.0)
    );
    assert!(
        near(at(10.0, 10.0), [0, 0, 255], 3),
        "the script's HUD: {:?}",
        at(10.0, 10.0)
    );
    assert!(
        near(at(350.0, 250.0), [0, 0, 0], 3),
        "nothing: {:?}",
        at(350.0, 250.0)
    );

    // Lit: dark but for the light on the red square's middle
    let mut runtime = game(dir.path(), |scene, dir| {
        let red = square(scene, dir, "red", [255, 0, 0, 255], (100.0, 100.0), 100.0);
        let lamp = scene.get_entity_mut(red).unwrap();
        lamp.set_or_create_attribute("light_radius", AttributeValue::Float(60.0))
            .unwrap();
        let camera = scene.default_camera.unwrap();
        scene
            .get_entity_mut(camera)
            .unwrap()
            .set_or_create_attribute("ambient_light", AttributeValue::String("#202020".into()))
            .unwrap();
    });
    let frame = shoot(&mut offscreen, &mut runtime, "lights");
    let at = |x: f32, y: f32| frame.get_pixel((2.0 * x) as u32, (2.0 * y) as u32);
    assert!(at(150.0, 150.0).0[0] > 230, "lit: {:?}", at(150.0, 150.0));
    assert!(at(102.0, 102.0).0[0] < 60, "dark: {:?}", at(102.0, 102.0));
}

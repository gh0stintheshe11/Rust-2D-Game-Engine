//! Shadows: entities and tilemaps with `casts_shadow` block the 2D lights,
//! which then light only what they reach. Occluders are lit; their shadows
//! fall behind them.

mod common;

use rust_2d_game_engine::render::{GpuTarget, Light, RenderEngine};
use rust_2d_game_engine::scene::{AttributeValue, Scene, TileCollision, Tilemap};
use std::path::Path;
use uuid::Uuid;

/// Whether `point` is inside the polygon `outline`.
fn inside(outline: &[(f32, f32)], point: (f32, f32)) -> bool {
    let mut crossings = 0;
    for index in 0..outline.len() {
        let (a, b) = (outline[index], outline[(index + 1) % outline.len()]);
        if (a.1 > point.1) != (b.1 > point.1) {
            let x = a.0 + (point.1 - a.1) / (b.1 - a.1) * (b.0 - a.0);
            if x > point.0 {
                crossings += 1;
            }
        }
    }
    crossings % 2 == 1
}

/// Whether `light` lights `point`: within its radius, and its outline when
/// something blocks it.
fn lights(light: &Light, point: (f32, f32)) -> bool {
    let distance = (point.0 - light.center.0).hypot(point.1 - light.center.1);
    distance < light.radius
        && light
            .outline
            .as_ref()
            .is_none_or(|outline| inside(outline, point))
}

/// A scene lit by a dim ambient light, its camera's frame from the world's
/// origin.
fn night() -> Scene {
    let mut scene = Scene::new("night").unwrap();
    let camera = scene.default_camera.unwrap();
    let camera = scene.get_entity_mut(camera).unwrap();
    camera.set_camera_size(800.0, 600.0).unwrap();
    camera.set_position(400.0, 300.0, 0.0).unwrap();
    camera
        .set_or_create_attribute("ambient_light", AttributeValue::String("#202020".into()))
        .unwrap();
    scene
}

fn entity(
    scene: &mut Scene,
    name: &str,
    position: (f32, f32),
    attributes: &[(&str, AttributeValue)],
) -> Uuid {
    let id = scene.create_entity(name).unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    entity.set_position(position.0, position.1, 0.0).unwrap();
    for (name, value) in attributes {
        entity.set_or_create_attribute(name, value.clone()).unwrap();
    }
    id
}

/// A lantern: a light without a sprite, at its `x`/`y`.
fn lantern(scene: &mut Scene, position: (f32, f32)) -> Uuid {
    entity(
        scene,
        "lantern",
        position,
        &[("light_radius", AttributeValue::Float(200.0))],
    )
}

/// A crate: a 20 x 20 sprite casting a shadow.
fn crate_(scene: &mut Scene, image: &Path, position: (f32, f32)) -> Uuid {
    let id = entity(
        scene,
        "crate",
        position,
        &[("casts_shadow", AttributeValue::Boolean(true))],
    );
    scene
        .get_entity_mut(id)
        .unwrap()
        .add_image(image.to_path_buf())
        .unwrap();
    id
}

/// The scene's lights, as the GPU renderer would draw them.
fn scene_lights(scene: &Scene) -> Vec<Light> {
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    renderer.set_gpu(Some(GpuTarget::new(
        eframe::wgpu::TextureFormat::Bgra8Unorm,
    )));
    let queue = renderer.render(scene);
    renderer
        .scene_effects(scene, &queue)
        .lighting
        .expect("lit")
        .lights
}

#[test]
fn test_occluders_are_lit_and_shadows_fall_behind_them() {
    let dir = common::temp_folder("rust2d_shadows_");
    let image = dir.path().join("crate.png");
    image::RgbaImage::new(20, 20).save(&image).unwrap();
    let mut scene = night();
    lantern(&mut scene, (100.0, 100.0));
    let crate_id = crate_(&mut scene, &image, (150.0, 90.0));

    let light = &scene_lights(&scene)[0];
    assert!(light.outline.is_some(), "blocked");
    assert!(lights(light, (160.0, 100.0)), "the crate is lit");
    assert!(lights(light, (140.0, 100.0)), "in front of it");
    assert!(!lights(light, (200.0, 100.0)), "behind it, dark");
    assert!(!lights(light, (280.0, 115.0)), "its shadow widens");
    assert!(lights(light, (200.0, 140.0)), "beside the shadow");
    assert!(lights(light, (40.0, 100.0)) && lights(light, (100.0, 250.0)));
    assert!(!lights(light, (400.0, 100.0)), "beyond the light's radius");

    // Hidden, or casting no shadow: the light's whole disc
    scene.get_entity_mut(crate_id).unwrap().visible = false;
    assert_eq!(scene_lights(&scene)[0].outline, None);
    let crate_ = scene.get_entity_mut(crate_id).unwrap();
    crate_.visible = true;
    crate_
        .set_or_create_attribute("casts_shadow", AttributeValue::Boolean(false))
        .unwrap();
    assert_eq!(scene_lights(&scene)[0].outline, None);

    // A light inside an occluder isn't blocked by it
    let crate_ = scene.get_entity_mut(crate_id).unwrap();
    crate_
        .set_or_create_attribute("casts_shadow", AttributeValue::Boolean(true))
        .unwrap();
    crate_.set_position(90.0, 90.0, 0.0).unwrap();
    assert_eq!(scene_lights(&scene)[0].outline, None);
}

#[test]
fn test_solid_tiles_and_slopes_cast_shadows_one_way_tiles_dont() {
    let mut scene = night();
    lantern(&mut scene, (100.0, 100.0));
    // The ground: two rows of solid tiles, from y = 160 down
    let mut map = Tilemap::new(Path::new("tiles.png").to_path_buf(), (32, 32));
    map.set_tile_collision(1, TileCollision::OneWay);
    map.set_tile_collision(2, TileCollision::SlopeUpRight);
    for column in 0..10 {
        map.set(column, 5, Some(0)).unwrap();
        map.set(column, 6, Some(0)).unwrap();
    }
    // A one-way plank, and a slope, over the ground left of the lantern
    map.set(1, 2, Some(1)).unwrap();
    map.set(0, 4, Some(2)).unwrap();
    let ground = entity(
        &mut scene,
        "ground",
        (0.0, 0.0),
        &[("casts_shadow", AttributeValue::Boolean(true))],
    );
    scene.get_entity_mut(ground).unwrap().tilemap = Some(Box::new(map));

    let light = &scene_lights(&scene)[0];
    assert!(lights(light, (110.0, 150.0)), "above the ground");
    assert!(lights(light, (110.0, 170.0)), "its top row is lit");
    assert!(!lights(light, (110.0, 200.0)), "the row under it isn't");
    // Down to its bottom, though the light gets there through the tile
    // beside it (each top tile used to shade the next one's corner)
    assert!(lights(light, (10.0, 190.0)), "the top row's bottom");
    // The plank lets the light through: the ground under it is lit
    assert!(lights(light, (48.0, 90.0)) && lights(light, (48.0, 158.0)));
    // The slope (rising to the right, from the bottom-left corner of cell
    // (0, 4) to its top-right one): lit, the ground under it in its shadow,
    // and light passing over its top
    assert!(lights(light, (28.0, 150.0)), "inside, near its surface");
    assert!(!lights(light, (16.0, 170.0)), "the ground under it");
    assert!(lights(light, (2.0, 135.0)), "over its top");
}

#[test]
fn test_turned_occluders_and_lights_with_sprites() {
    let dir = common::temp_folder("rust2d_shadows_");
    let image = dir.path().join("plank.png");
    image::RgbaImage::new(100, 10).save(&image).unwrap();
    let lamp_image = dir.path().join("lamp.png");
    image::RgbaImage::new(10, 10).save(&lamp_image).unwrap();
    let mut scene = night();
    // A lamp with a sprite: lighting from its sprite's middle, (100, 100)
    let lamp = lantern(&mut scene, (95.0, 95.0));
    scene
        .get_entity_mut(lamp)
        .unwrap()
        .add_image(lamp_image)
        .unwrap();
    // A plank standing upright to its right, turned a quarter around its
    // middle, (200, 100): from y = 50 to 150 at x = 200
    let plank = crate_(&mut scene, &image, (150.0, 95.0));
    scene
        .get_entity_mut(plank)
        .unwrap()
        .set_or_create_attribute("rotation", AttributeValue::Float(90.0))
        .unwrap();
    let light = &scene_lights(&scene)[0];
    assert_eq!(light.center, (100.0, 100.0));
    assert!(!lights(light, (250.0, 100.0)), "behind the plank");
    assert!(lights(light, (250.0, 220.0)), "below it");
}

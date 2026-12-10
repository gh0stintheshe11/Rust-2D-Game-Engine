use rust_2d_game_engine::render::{
    Camera, RenderEngine, camera_frame, game_view, parse_color, sheet_frame,
};
use rust_2d_game_engine::scene::{AttributeType, AttributeValue, Scene};
use std::path::PathBuf;
use tempfile::TempPath;
use uuid::Uuid;

/// Write a `width` x `height` PNG to a fresh temp file, removed when the
/// returned path is dropped.
fn temp_png(width: u32, height: u32) -> TempPath {
    let path = tempfile::Builder::new()
        .prefix("rust2d_render_")
        .suffix(".png")
        .tempfile()
        .unwrap()
        .into_temp_path();
    image::RgbaImage::new(width, height).save(&path).unwrap();
    path
}

fn sprite(scene: &mut Scene, name: &str, image: PathBuf, position: (f32, f32, f32)) -> Uuid {
    let id = scene.create_entity(name).unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    entity.add_image(image).unwrap();
    entity
        .set_position(position.0, position.1, position.2)
        .unwrap();
    id
}

fn set_camera(scene: &mut Scene, center: (f32, f32), size: (f32, f32), zoom: f32) {
    let camera_id = scene.default_camera.unwrap();
    let camera = scene.get_entity_mut(camera_id).unwrap();
    camera.set_x(center.0).unwrap();
    camera.set_y(center.1).unwrap();
    camera.set_camera_size(size.0, size.1).unwrap();
    camera.set_camera_zoom(zoom).unwrap();
}

#[test]
fn test_camera_operations() {
    let mut camera = Camera::new();
    assert_eq!(camera.position, (0.0, 0.0));
    assert_eq!(camera.zoom, 1.0);

    camera.move_by(10.0, 5.0);
    assert_eq!(camera.position, (10.0, 5.0));

    camera.zoom_by(2.0);
    assert_eq!(camera.zoom, 2.0);

    let screen_pos = camera.world_to_screen((15.0, 10.0));
    assert_eq!(screen_pos, ((15.0 - 10.0) * 2.0, (10.0 - 5.0) * 2.0));

    camera.reset();
    assert_eq!(camera.position, (0.0, 0.0));
    assert_eq!(camera.zoom, 1.0);
}

#[test]
fn test_viewport_update() {
    let mut renderer = RenderEngine::new();
    assert_eq!(renderer.get_viewport_size(), (0.0, 0.0));
    renderer.update_viewport_size(800.0, 600.0);
    assert_eq!(renderer.get_viewport_size(), (800.0, 600.0));
}

#[test]
fn test_render_queue_and_texture_cache() {
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    renderer.camera.zoom = 2.0;

    let mut scene = Scene::new("test_scene").unwrap();
    let (front_image, back_image) = (temp_png(4, 2), temp_png(8, 8));
    let front = sprite(
        &mut scene,
        "front",
        front_image.to_path_buf(),
        (10.0, 20.0, 1.0),
    );
    let back = sprite(
        &mut scene,
        "back",
        back_image.to_path_buf(),
        (0.0, 0.0, -1.0),
    );

    let queue = renderer.render(&scene);
    assert_eq!(queue.len(), 2);
    assert_eq!(queue[0].entity_id, back, "lower z is drawn first");
    assert_eq!(queue[1].entity_id, front);
    assert_eq!(queue[1].screen_pos, (20.0, 40.0));
    assert_eq!(queue[1].screen_size, (8.0, 4.0), "pixel size times zoom");

    assert_eq!(renderer.get_memory_usage(), (4 * 2 + 8 * 8) * 4);

    // Painting takes a texture's id: the same, uploaded once, as its handle's
    let ctx = egui::Context::default();
    let id = renderer.egui_texture_id(&ctx, queue[0].texture_id);
    assert!(id.is_some());
    assert_eq!(renderer.egui_texture_id(&ctx, queue[0].texture_id), id);
    let handle = renderer.get_egui_texture(&ctx, queue[0].texture_id);
    assert_eq!(handle.map(|handle| handle.id()), id);
    assert_ne!(renderer.egui_texture_id(&ctx, queue[1].texture_id), id);
    assert_eq!(renderer.egui_texture_id(&ctx, Uuid::new_v4()), None);

    renderer.clear_cache();
    assert_eq!(renderer.get_memory_usage(), 0);
}

#[test]
fn test_missing_images_and_nan_depth_are_harmless() {
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let mut scene = Scene::new("test_scene").unwrap();
    sprite(
        &mut scene,
        "missing",
        PathBuf::from("/nonexistent/sprite.png"),
        (0.0, 0.0, 0.0),
    );
    // More than 20 sprites, some with a NaN depth (only possible by writing
    // the attribute directly, e.g. corrupted data): sorting must not panic
    let image = temp_png(2, 2);
    for i in 0..30 {
        let id = sprite(
            &mut scene,
            &format!("s{}", i),
            image.to_path_buf(),
            (i as f32, 0.0, i as f32),
        );
        if i % 3 == 0 {
            let entity = scene.get_entity_mut(id).unwrap();
            let z = entity.get_attribute_by_name("z").unwrap().id;
            entity.attributes.get_mut(&z).unwrap().value = AttributeValue::Float(f32::NAN);
        }
    }

    let queue = renderer.render(&scene);
    assert_eq!(queue.len(), 30, "the missing image is skipped");
    // Rendering again doesn't retry or fail
    assert_eq!(renderer.render(&scene).len(), 30);
}

#[test]
fn test_rotation_and_scale_attributes() {
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let mut scene = Scene::new("test_scene").unwrap();
    let image_file = temp_png(10, 10);
    let id = sprite(&mut scene, "s", image_file.to_path_buf(), (0.0, 0.0, 0.0));
    let entity = scene.get_entity_mut(id).unwrap();
    entity
        .create_attribute(
            "rotation",
            AttributeType::Float,
            AttributeValue::Float(90.0),
        )
        .unwrap();
    entity
        .create_attribute(
            "scale",
            AttributeType::Vector2,
            AttributeValue::Vector2(2.0, 3.0),
        )
        .unwrap();

    let entry = &renderer.render(&scene)[0];
    assert!((entry.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert_eq!(entry.screen_size, (20.0, 30.0));
}

#[test]
fn test_grid_lines_generation() {
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    assert!(!renderer.get_grid_lines().is_empty());
}

#[test]
fn test_camera_bounds_follow_zoom() {
    let renderer = RenderEngine::new();
    let mut scene = Scene::new("test_scene").unwrap();
    set_camera(&mut scene, (100.0, 50.0), (200.0, 100.0), 2.0);

    let bounds = renderer.get_game_camera_bounds(&scene);
    // Zoom 2 frames half the camera size: 100 x 50 around (100, 50)
    let (top_left, top_right) = bounds[0];
    assert_eq!(top_left, (50.0, 25.0));
    assert_eq!(top_right, (150.0, 25.0));
}

#[test]
fn test_game_view_fits_and_letterboxes_the_camera() {
    let mut scene = Scene::new("test_scene").unwrap();
    set_camera(&mut scene, (200.0, 150.0), (400.0, 300.0), 1.0);

    // Same aspect ratio: scaled 2x, filling the viewport
    let view = game_view(&scene, (800.0, 600.0)).unwrap();
    assert_eq!(view.camera.zoom, 2.0);
    assert_eq!(view.camera.world_to_screen((0.0, 0.0)), (0.0, 0.0));
    assert_eq!(view.frame, (0.0, 0.0, 800.0, 600.0));

    // Wider viewport: bars left and right, frame centered
    let view = game_view(&scene, (1000.0, 600.0)).unwrap();
    assert_eq!(view.camera.zoom, 2.0);
    assert_eq!(view.frame, (100.0, 0.0, 800.0, 600.0));
    assert_eq!(view.camera.world_to_screen((0.0, 0.0)), (100.0, 0.0));
    assert_eq!(view.camera.world_to_screen((400.0, 300.0)), (900.0, 600.0));

    // Degenerate viewport
    assert!(game_view(&scene, (0.0, 600.0)).is_none());
}

#[test]
fn test_parse_color() {
    assert_eq!(
        parse_color("#ff8000"),
        Ok(egui::Color32::from_rgb(255, 128, 0))
    );
    assert_eq!(
        parse_color("#FF800080"),
        Ok(egui::Color32::from_rgba_unmultiplied(255, 128, 0, 128))
    );
    for invalid in ["ff8000", "#ff80", "#gg0000", "#ff8000801", "red", "", "#"] {
        assert!(parse_color(invalid).is_err(), "{:?}", invalid);
    }
}

#[test]
fn test_camera_frame() {
    let mut scene = Scene::new("test_scene").unwrap();
    set_camera(&mut scene, (100.0, 50.0), (200.0, 100.0), 2.0);
    let frame = camera_frame(&scene).unwrap();
    // Zoom 2 shows half the camera size of the world, centered on x/y
    assert_eq!(frame.world_min, (50.0, 25.0));
    assert_eq!(frame.world_size, (100.0, 50.0));
    assert_eq!(frame.size, (200.0, 100.0), "text coordinates ignore zoom");

    set_camera(&mut scene, (0.0, 0.0), (0.0, 100.0), 1.0);
    assert!(camera_frame(&scene).is_none(), "a zero-width camera");
}

#[test]
fn test_flip_opacity_and_tint() {
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let mut scene = Scene::new("test_scene").unwrap();
    let image = temp_png(4, 4);
    let attributes = |scene: &mut Scene, id: Uuid, values: Vec<(&str, AttributeValue)>| {
        let entity = scene.get_entity_mut(id).unwrap();
        for (name, value) in values {
            entity.set_or_create_attribute(name, value).unwrap();
        }
    };

    let plain = sprite(&mut scene, "plain", image.to_path_buf(), (0.0, 0.0, 0.0));
    let styled = sprite(&mut scene, "styled", image.to_path_buf(), (10.0, 0.0, 1.0));
    attributes(
        &mut scene,
        styled,
        vec![
            ("flip_x", AttributeValue::Boolean(true)),
            ("opacity", AttributeValue::Float(0.5)),
            ("tint", AttributeValue::String("#ff0000".to_string())),
        ],
    );
    let upside_down = sprite(
        &mut scene,
        "upside_down",
        image.to_path_buf(),
        (20.0, 0.0, 2.0),
    );
    attributes(
        &mut scene,
        upside_down,
        vec![("flip_y", AttributeValue::Boolean(true))],
    );
    let broken = sprite(&mut scene, "broken", image.to_path_buf(), (30.0, 0.0, 3.0));
    attributes(
        &mut scene,
        broken,
        vec![("tint", AttributeValue::String("red".to_string()))],
    );

    let queue = renderer.render(&scene);
    let entry = |id: Uuid| queue.iter().find(|entry| entry.entity_id == id).unwrap();
    let uv = |min: (f32, f32), max: (f32, f32)| {
        egui::Rect::from_min_max(egui::pos2(min.0, min.1), egui::pos2(max.0, max.1))
    };
    assert_eq!(entry(plain).uv, uv((0.0, 0.0), (1.0, 1.0)));
    assert_eq!(entry(plain).tint, egui::Color32::WHITE);
    assert_eq!(entry(styled).uv, uv((1.0, 0.0), (0.0, 1.0)), "mirrored");
    assert_eq!(entry(styled).tint, egui::Color32::RED.gamma_multiply(0.5));
    assert_eq!(entry(upside_down).uv, uv((0.0, 1.0), (1.0, 0.0)));
    assert_eq!(
        entry(broken).tint,
        egui::Color32::WHITE,
        "an invalid tint is ignored"
    );
}

#[test]
fn test_sprite_sheet_frames() {
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let mut scene = Scene::new("test_scene").unwrap();
    // 64 x 32 pixels: a grid of 4 x 2 frames of 16 x 16
    let image_file = temp_png(64, 32);
    let id = sprite(
        &mut scene,
        "runner",
        image_file.to_path_buf(),
        (0.0, 0.0, 0.0),
    );
    let set = |scene: &mut Scene, name: &str, value: AttributeValue| {
        scene
            .get_entity_mut(id)
            .unwrap()
            .set_or_create_attribute(name, value)
            .unwrap();
    };
    set(
        &mut scene,
        "frame_size",
        AttributeValue::Vector2(16.0, 16.0),
    );
    let uv_min = |renderer: &mut RenderEngine, scene: &Scene| {
        let entry = renderer.render(scene).remove(0);
        assert_eq!(entry.screen_size, (16.0, 16.0), "one frame's size");
        (entry.uv.min.x, entry.uv.min.y)
    };

    assert_eq!(
        uv_min(&mut renderer, &scene),
        (0.0, 0.0),
        "frame 0 by default"
    );
    set(&mut scene, "frame", AttributeValue::Integer(5));
    assert_eq!(uv_min(&mut renderer, &scene), (0.25, 0.5), "second row");
    set(&mut scene, "frame", AttributeValue::Integer(9));
    assert_eq!(uv_min(&mut renderer, &scene), (0.25, 0.0), "numbers wrap");
    set(&mut scene, "frame", AttributeValue::Integer(-1));
    assert_eq!(
        uv_min(&mut renderer, &scene),
        (0.75, 0.5),
        "and wrap backwards"
    );

    // Mirroring flips within the frame
    set(&mut scene, "flip_x", AttributeValue::Boolean(true));
    let entry = renderer.render(&scene).remove(0);
    assert_eq!((entry.uv.min.x, entry.uv.max.x), (1.0, 0.75));

    // A frame size larger than the image is the whole image
    let (uv, size) = sheet_frame((10, 10), (64.0, 64.0), 3);
    assert_eq!(
        uv,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
    );
    assert_eq!(size, (10.0, 10.0));
}

#[test]
fn test_atlas_frames_are_drawn_where_they_go_untrimmed() {
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let dir = tempfile::tempdir().unwrap();
    // A 64 x 16 image: an idle frame, a jump frame trimmed to 10 x 12 at
    // (2, 4) of its 16 x 16, a landing frame; "air" plays the last two
    image::RgbaImage::new(64, 16)
        .save(dir.path().join("hero.png"))
        .unwrap();
    let atlas = dir.path().join("hero.json");
    std::fs::write(
        &atlas,
        r#"{"frames": {
            "idle": {"frame": {"x": 0, "y": 0, "w": 16, "h": 16}},
            "jump": {"frame": {"x": 16, "y": 0, "w": 10, "h": 12},
                "spriteSourceSize": {"x": 2, "y": 4, "w": 10, "h": 12},
                "sourceSize": {"w": 16, "h": 16}, "duration": 200},
            "land": {"frame": {"x": 32, "y": 0, "w": 16, "h": 16}, "duration": 100}
        }, "meta": {"image": "hero.png", "frameTags": [{"name": "air", "from": 1, "to": 2}]}}"#,
    )
    .unwrap();
    let mut scene = Scene::new("atlas").unwrap();
    let id = sprite(
        &mut scene,
        "hero",
        dir.path().join("hero.png"),
        (100.0, 50.0, 0.0),
    );
    let set = |scene: &mut Scene, name: &str, value: AttributeValue| {
        scene
            .get_entity_mut(id)
            .unwrap()
            .set_or_create_attribute(name, value)
            .unwrap();
    };
    set(
        &mut scene,
        "atlas",
        AttributeValue::String(atlas.to_string_lossy().into_owned()),
    );
    let entry = |renderer: &mut RenderEngine, scene: &Scene| renderer.render(scene).remove(0);
    let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4;

    // Frame 0 by default
    let idle = entry(&mut renderer, &scene);
    assert_eq!(
        (idle.screen_pos, idle.screen_size),
        ((100.0, 50.0), (16.0, 16.0))
    );
    assert_eq!((idle.uv.min.x, idle.uv.max.x), (0.0, 0.25));
    // By name: the trimmed frame where it goes in its whole size
    set(
        &mut scene,
        "frame_name",
        AttributeValue::String("jump".into()),
    );
    let jump = entry(&mut renderer, &scene);
    assert_eq!(
        (jump.screen_pos, jump.screen_size),
        ((102.0, 54.0), (10.0, 12.0))
    );
    assert_eq!((jump.uv.min.x, jump.uv.max.x), (0.25, 26.0 / 64.0));
    assert_eq!(jump.uv.max.y, 0.75);
    let size = rust_2d_game_engine::scene::entity_size(scene.get_entity(id).unwrap());
    assert_eq!(
        size,
        Some((16.0, 16.0)),
        "the whole frame's size, for its body"
    );
    // Mirrored, it goes where the mirrored frame would have it
    set(&mut scene, "flip_x", AttributeValue::Boolean(true));
    let flipped = entry(&mut renderer, &scene);
    assert_eq!(flipped.screen_pos, (104.0, 54.0));
    assert_eq!((flipped.uv.min.x, flipped.uv.max.x), (26.0 / 64.0, 0.25));
    set(&mut scene, "flip_x", AttributeValue::Boolean(false));
    // Turned, it turns with the whole frame, around its middle
    set(&mut scene, "rotation", AttributeValue::Float(90.0));
    let turned = entry(&mut renderer, &scene);
    assert!(
        close(turned.screen_pos, (101.0, 51.0)),
        "{:?}",
        turned.screen_pos
    );
    set(&mut scene, "rotation", AttributeValue::Float(0.0));

    // A tag plays its frames, each as long as the atlas says
    set(
        &mut scene,
        "frame_name",
        AttributeValue::String(String::new()),
    );
    set(
        &mut scene,
        "animation",
        AttributeValue::String("air".into()),
    );
    let frame = |scene: &mut Scene, dt: f32| {
        assert!(rust_2d_game_engine::render::advance_animations(scene, dt).is_empty());
        scene.get_entity(id).unwrap().get_float("frame")
    };
    assert_eq!(frame(&mut scene, 0.1), Some(1.0));
    assert_eq!(frame(&mut scene, 0.15), Some(2.0));
    assert_eq!(frame(&mut scene, 0.1), Some(1.0), "around again");
    set(
        &mut scene,
        "animation",
        AttributeValue::String("fly".into()),
    );
    let problems = rust_2d_game_engine::render::advance_animations(&mut scene, 0.1);
    assert!(problems[0].contains("fly"), "{:?}", problems);

    // An atlas that can't be read: the whole image, and a warning
    set(
        &mut scene,
        "animation",
        AttributeValue::String(String::new()),
    );
    set(
        &mut scene,
        "atlas",
        AttributeValue::String("missing.json".into()),
    );
    let plain = entry(&mut renderer, &scene);
    assert_eq!(plain.screen_size, (64.0, 16.0));
}

#[test]
fn test_sensor_and_one_way_outlines_have_their_own_colors() {
    use rust_2d_game_engine::physics::{ColliderOutline, ColliderShape};
    use rust_2d_game_engine::render::{
        ONE_WAY_OUTLINE_COLOR, SENSOR_OUTLINE_COLOR, paint_collider_outline,
    };

    // The stroke colors painted for each outline
    let colors = |is_sensor: bool, one_way: bool| -> Vec<egui::Color32> {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for shape in [ColliderShape::Circle, ColliderShape::Rectangle] {
                let outline = ColliderOutline {
                    center: (50.0, 50.0),
                    size: (20.0, 20.0),
                    rotation: 0.0,
                    shape,
                    is_sensor,
                    one_way,
                };
                paint_collider_outline(ui.painter(), &outline, egui::Pos2::ZERO);
            }
        });
        // Nothing renders here; textures don't need uploading
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|clipped| match clipped.shape {
                egui::Shape::Circle(circle) => Some(circle.stroke.color),
                egui::Shape::LineSegment { stroke, .. } => Some(stroke.color),
                egui::Shape::Path(path) => match path.stroke.color {
                    egui::epaint::ColorMode::Solid(color) => Some(color),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        colors(false, false),
        vec![egui::Color32::RED, egui::Color32::BLUE]
    );
    assert_eq!(colors(true, false), vec![SENSOR_OUTLINE_COLOR; 2]);
    // A one-way tile's outline is its top edge
    assert_eq!(
        colors(false, true),
        vec![egui::Color32::RED, ONE_WAY_OUTLINE_COLOR]
    );
}

#[test]
fn test_tilemaps_draw_their_visible_tiles_as_one_mesh() {
    use rust_2d_game_engine::render::paint_sprites;
    use rust_2d_game_engine::scene::Tilemap;

    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let mut scene = Scene::new("test_scene").unwrap();
    // A tileset of two 16 x 16 tiles side by side
    let tileset = temp_png(32, 16);
    let mut map = Tilemap::new(tileset.to_path_buf(), (16, 16));
    map.set(0, 0, Some(0)).unwrap();
    map.set(1, 0, Some(1)).unwrap();
    map.set(5, 3, Some(0)).unwrap();
    let id = scene.create_entity("ground").unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    entity.set_position(100.0, 50.0, 0.0).unwrap();
    entity.tilemap = Some(Box::new(map));

    let queue = renderer.render(&scene);
    assert_eq!(queue.len(), 1, "one entry for the whole map");
    let entry = &queue[0];
    assert_eq!(entry.entity_id, id);
    assert_eq!(entry.screen_pos, (100.0, 50.0));
    assert_eq!(entry.screen_size, (96.0, 64.0), "6 x 4 cells");
    let tiles = entry.quads.as_ref().expect("a tilemap draws quads");
    let rects: Vec<egui::Rect> = tiles.iter().map(|tile| tile.rect).collect();
    let rect = |x: f32, y: f32| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(16.0, 16.0));
    assert_eq!(
        rects,
        vec![rect(100.0, 50.0), rect(116.0, 50.0), rect(180.0, 98.0)]
    );
    // Tile 1 is the tileset's right half, half a texel in on every side
    let uv = tiles[1].uv;
    assert_eq!((uv.min.x, uv.max.x), (0.5 + 0.5 / 32.0, 1.0 - 0.5 / 32.0));
    assert_eq!((uv.min.y, uv.max.y), (0.5 / 16.0, 1.0 - 0.5 / 16.0));

    // Only the cells in the viewport are drawn
    renderer.camera.position = (150.0, 0.0);
    let queue = renderer.render(&scene);
    assert_eq!(
        queue[0].quads.as_ref().unwrap().len(),
        1,
        "the first two cells are left of it"
    );

    // ...all of them in one mesh
    renderer.camera.position = (0.0, 0.0);
    let queue = renderer.render(&scene);
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        paint_sprites(ui.painter(), egui::Pos2::ZERO, &queue, |_| {
            Some(egui::TextureId::User(7))
        });
    });
    output.textures_delta.clear();
    let meshes: Vec<usize> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) => Some(mesh.vertices.len()),
            _ => None,
        })
        .collect();
    assert_eq!(meshes, vec![12], "3 tiles, 4 vertices each");
}

#[test]
fn test_hud_items_paint_in_order_scaled_with_the_frame() {
    use rust_2d_game_engine::render::{
        HudButton, HudCircle, HudImage, HudItem, HudLine, HudRect, paint_hud,
    };

    let white = egui::Color32::WHITE;
    let items = vec![
        HudItem::Rect(HudRect {
            position: (10.0, 10.0),
            size: (100.0, 50.0),
            color: egui::Color32::RED,
            radius: 4.0,
            outline: (white, 2.0),
        }),
        // Only a width: the height keeps the 16 x 8 image's proportions
        HudItem::Image(HudImage {
            path: PathBuf::from("icon.png"),
            position: (20.0, 20.0),
            size: (Some(32.0), None),
            tint: white,
        }),
        HudItem::Line(HudLine {
            from: (0.0, 0.0),
            to: (50.0, 25.0),
            color: white,
            width: 3.0,
        }),
        HudItem::Circle(HudCircle {
            center: (60.0, 40.0),
            radius: 10.0,
            color: egui::Color32::GREEN,
            outline: (white, 1.0),
        }),
        HudItem::Button(HudButton {
            label: "Go".to_string(),
            position: (0.0, 100.0),
            size: (80.0, 30.0),
            text_size: 20.0,
            text_color: white,
            background: egui::Color32::BLUE,
            radius: 6.0,
            outline: (white, 1.0),
            font: None,
        }),
    ];
    // The frame's top-left corner at (100, 50), 2 screen pixels per frame pixel
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        paint_hud(
            ui.painter(),
            &items,
            egui::pos2(100.0, 50.0),
            2.0,
            |path| {
                assert_eq!(path, std::path::Path::new("icon.png"));
                Some((egui::TextureId::User(3), (16, 8)))
            },
            |_| egui::FontFamily::Proportional,
        );
    });
    output.textures_delta.clear();
    let shapes: Vec<egui::Shape> = output.shapes.into_iter().map(|c| c.shape).collect();
    let rect = |min: (f32, f32), size: (f32, f32)| {
        egui::Rect::from_min_size(egui::pos2(min.0, min.1), egui::vec2(size.0, size.1))
    };
    match &shapes[..] {
        [
            egui::Shape::Rect(panel),
            egui::Shape::Mesh(image),
            egui::Shape::LineSegment { points, stroke },
            egui::Shape::Circle(circle),
            egui::Shape::Rect(button),
            egui::Shape::Text(label),
        ] => {
            assert_eq!(*points, [egui::pos2(100.0, 50.0), egui::pos2(200.0, 100.0)]);
            assert_eq!(stroke.width, 6.0);
            assert_eq!(
                (circle.center, circle.radius),
                (egui::pos2(220.0, 130.0), 20.0)
            );
            assert_eq!(circle.fill, egui::Color32::GREEN);
            assert_eq!(panel.rect, rect((120.0, 70.0), (200.0, 100.0)));
            assert_eq!(panel.fill, egui::Color32::RED);
            assert_eq!(image.texture_id, egui::TextureId::User(3));
            assert_eq!(image.calc_bounds(), rect((140.0, 90.0), (64.0, 32.0)));
            assert_eq!(button.rect, rect((100.0, 250.0), (160.0, 60.0)));
            assert_eq!(button.fill, egui::Color32::BLUE);
            let text = label.visual_bounding_rect();
            assert!(
                (text.center().x - 180.0).abs() < 1.0 && (text.center().y - 280.0).abs() < 4.0,
                "the label is centered on the button: {:?}",
                text
            );
        }
        other => panic!("painted in order: {:?}", other),
    }
}

#[test]
fn test_hud_labels_align_in_their_box_and_clips_cut_what_follows() {
    use rust_2d_game_engine::render::{HudClip, HudItem, HudLabel, HudRect, TextAlign, paint_hud};

    let white = egui::Color32::WHITE;
    // Boxes at frame pixels (10, 20) to (210, 60), 10 of padding
    let label = |text: &str, align| {
        HudItem::Label(HudLabel {
            text: text.to_string(),
            position: (10.0, 20.0),
            size: (200.0, 40.0),
            text_size: 16.0,
            color: white,
            align,
            padding: 10.0,
            font: None,
        })
    };
    let square = HudItem::Rect(HudRect {
        position: (0.0, 0.0),
        size: (300.0, 300.0),
        color: white,
        radius: 0.0,
        outline: (egui::Color32::TRANSPARENT, 0.0),
    });
    let items = vec![
        label("Left", TextAlign::Left),
        label("Right", TextAlign::Right),
        HudItem::Clip(Some(HudClip {
            position: (50.0, 50.0),
            size: (100.0, 60.0),
        })),
        square.clone(),
        HudItem::Clip(None),
        square,
    ];
    // The frame's top-left corner at (100, 50), 2 screen pixels per frame pixel
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        paint_hud(
            ui.painter(),
            &items,
            egui::pos2(100.0, 50.0),
            2.0,
            |_| None,
            |_| egui::FontFamily::Proportional,
        );
    });
    output.textures_delta.clear();
    let rect = |min: (f32, f32), size: (f32, f32)| {
        egui::Rect::from_min_size(egui::pos2(min.0, min.1), egui::vec2(size.0, size.1))
    };
    let [left, right, clipped, whole] = &output.shapes[..] else {
        panic!("painted in order: {:?}", output.shapes);
    };
    let bounds = |shape: &egui::Shape| match shape {
        egui::Shape::Text(text) => text.visual_bounding_rect(),
        other => panic!("a text: {:?}", other),
    };
    // Screen x 140 is 10 into the box, x 500 10 from its end; y 130 its middle
    let (left_text, right_text) = (bounds(&left.shape), bounds(&right.shape));
    assert!((left_text.left() - 140.0).abs() < 3.0, "{:?}", left_text);
    assert!((right_text.right() - 500.0).abs() < 3.0, "{:?}", right_text);
    assert!(
        (left_text.center().y - 130.0).abs() < 4.0,
        "{:?}",
        left_text
    );
    // Texts are cut at their boxes, shapes after a clip at its rectangle
    assert_eq!(left.clip_rect, rect((120.0, 90.0), (400.0, 80.0)));
    assert_eq!(clipped.clip_rect, rect((200.0, 150.0), (200.0, 120.0)));
    assert!(
        whole
            .clip_rect
            .contains_rect(rect((100.0, 50.0), (600.0, 600.0))),
        "a clip ends with Clip(None): {:?}",
        whole.clip_rect
    );
}

#[test]
fn test_animated_tiles_change_with_the_clock() {
    use rust_2d_game_engine::scene::{TileAnimation, Tilemap};

    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let mut scene = Scene::new("test_scene").unwrap();
    // Four 16 x 16 tiles side by side; tile 0 cycles 0, 2, 3 at 4 fps
    let tileset = temp_png(64, 16);
    let mut map = Tilemap::new(tileset.to_path_buf(), (16, 16));
    map.set(0, 0, Some(0)).unwrap();
    map.set(1, 0, Some(1)).unwrap();
    map.set_tile_animation(0, Some(TileAnimation::new(vec![0, 2, 3], 4.0).unwrap()));
    let id = scene.create_entity("water").unwrap();
    scene.get_entity_mut(id).unwrap().tilemap = Some(Box::new(map));

    // The tile each cell shows, from its texture rectangle's left edge
    let shown = |renderer: &mut RenderEngine| -> Vec<u32> {
        let queue = renderer.render(&scene);
        let quads = queue[0].quads.as_ref().unwrap();
        quads
            .iter()
            .map(|quad| (quad.uv.min.x * 4.0) as u32)
            .collect()
    };
    assert_eq!(shown(&mut renderer), vec![0, 1]);
    renderer.advance_tile_animations(0.3);
    assert_eq!(shown(&mut renderer), vec![2, 1], "a quarter second in");
    renderer.advance_tile_animations(0.25);
    assert_eq!(shown(&mut renderer), vec![3, 1]);
    renderer.advance_tile_animations(f32::NAN);
    renderer.advance_tile_animations(-5.0);
    assert_eq!(
        shown(&mut renderer),
        vec![3, 1],
        "only time going forward counts"
    );
    renderer.reset_tile_animations();
    assert_eq!(shown(&mut renderer), vec![0, 1]);
}

#[test]
fn test_pixel_art_draws_images_unsmoothed() {
    use rust_2d_game_engine::scene::Tilemap;

    let image = temp_png(32, 16);
    let mut scene = Scene::new("test_scene").unwrap();
    let mut map = Tilemap::new(image.to_path_buf(), (16, 16));
    map.set(0, 0, Some(1)).unwrap();
    let id = scene.create_entity("ground").unwrap();
    scene.get_entity_mut(id).unwrap().tilemap = Some(Box::new(map));
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let ctx = egui::Context::default();
    let options = |renderer: &mut RenderEngine| {
        let (texture, _) = renderer.image_texture(&ctx, &image).unwrap();
        let manager = ctx.tex_manager();
        let manager = manager.read();
        manager.meta(texture).unwrap().options
    };
    assert!(!renderer.pixel_art());
    assert_eq!(options(&mut renderer), egui::TextureOptions::LINEAR);

    // Uploaded again, unfiltered; tiles aren't inset
    renderer.set_pixel_art(true);
    assert!(renderer.pixel_art());
    assert_eq!(options(&mut renderer), egui::TextureOptions::NEAREST);
    let queue = renderer.render(&scene);
    let uv = queue[0].quads.as_ref().unwrap()[0].uv;
    assert_eq!(
        (uv.min.x, uv.max.x, uv.min.y, uv.max.y),
        (0.5, 1.0, 0.0, 1.0)
    );
}

#[test]
fn test_game_fonts_draw_text_from_project_files() {
    use rust_2d_game_engine::render::GameFonts;

    // A real font: one of egui's own, as a file of the project would be
    let bytes = {
        let definitions = egui::FontDefinitions::default();
        let data = definitions.font_data.values().next().unwrap().clone();
        let bytes: &[u8] = (*data.font).as_ref();
        bytes.to_vec()
    };
    let font = tempfile::Builder::new()
        .prefix("rust2d_render_")
        .suffix(".ttf")
        .tempfile()
        .unwrap()
        .into_temp_path();
    std::fs::write(&font, bytes).unwrap();
    let broken = tempfile::Builder::new()
        .prefix("rust2d_render_")
        .suffix(".ttf")
        .tempfile()
        .unwrap()
        .into_temp_path();
    std::fs::write(&broken, b"not a font at all").unwrap();
    let missing = PathBuf::from("no/such/font.ttf");

    let ctx = egui::Context::default();
    let mut fonts = GameFonts::default();
    let mut families = Vec::new();
    for _ in 0..3 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            // Drawing with whatever family it gives never fails
            let family = fonts.family(ui.ctx(), &font);
            ui.label(egui::RichText::new("Hello ✓ 你").family(family.clone()));
            families.push(family);
            for other in [&broken.to_path_buf(), &missing] {
                let family = fonts.family(ui.ctx(), other);
                assert_eq!(family, egui::FontFamily::Proportional, "{:?}", other);
                ui.label(egui::RichText::new("Hello").family(family));
            }
        });
        output.textures_delta.clear();
    }
    assert!(
        matches!(families.last(), Some(egui::FontFamily::Name(_))),
        "its own family once egui has it: {:?}",
        families
    );
}

#[test]
fn test_blend_modes_and_shaders_reach_the_render_queue() {
    use rust_2d_game_engine::render::{BlendMode, SceneDraw, SceneEffects};

    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let mut scene = Scene::new("blend").unwrap();
    let image = temp_png(4, 4);
    let glow = sprite(&mut scene, "glow", image.to_path_buf(), (0.0, 0.0, 0.0));
    let shaded = sprite(&mut scene, "shaded", image.to_path_buf(), (10.0, 0.0, 1.0));
    let wrong = sprite(&mut scene, "wrong", image.to_path_buf(), (20.0, 0.0, 2.0));
    for (id, name, value) in [
        (glow, "blend", AttributeValue::String("add".into())),
        (
            shaded,
            "shader",
            AttributeValue::String("shaders/wave.wgsl".into()),
        ),
        (shaded, "shader_param2", AttributeValue::Float(0.5)),
        (wrong, "blend", AttributeValue::String("glow".into())),
    ] {
        let entity = scene.get_entity_mut(id).unwrap();
        entity.set_or_create_attribute(name, value).unwrap();
    }
    let queue = renderer.render(&scene);
    let entry = |id: Uuid| queue.iter().find(|entry| entry.entity_id == id).unwrap();
    assert_eq!(entry(glow).blend, BlendMode::Add);
    assert_eq!(entry(wrong).blend, BlendMode::Alpha, "an unknown mode");
    let shader = entry(shaded).shader.clone().unwrap();
    assert!(
        shader.path.ends_with("shaders/wave.wgsl"),
        "{:?}",
        shader.path
    );
    assert_eq!(shader.params, [0.0, 0.5, 0.0, 0.0]);
    assert!(entry(glow).shader.is_none());

    // Painted by egui, an additive sprite has no opacity (premultiplied, it
    // only adds)
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let draw = SceneDraw {
            queue: &queue,
            origin: egui::Pos2::ZERO,
            clip: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)),
            effects: &SceneEffects::default(),
            frame_scale: 1.0,
            time: 0.0,
        };
        renderer.paint_scene(ui.painter(), &draw);
    });
    output.textures_delta.clear();
    let alphas: Vec<u8> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) => Some(mesh.vertices.iter().map(|v| v.color.a())),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(alphas, [[0; 4], [255; 4], [255; 4]].concat());
}

#[test]
fn test_the_gpu_renderer_gets_lights_and_post_effects() {
    use rust_2d_game_engine::render::{GpuTarget, Light, PostEffect, SceneDraw};

    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(800.0, 600.0);
    let mut scene = Scene::new("lights").unwrap();
    let image = temp_png(4, 4);
    // A lamp on a sprite (lit from its middle), and a torch without one
    let lamp = sprite(&mut scene, "lamp", image.to_path_buf(), (100.0, 50.0, 0.0));
    let torch = scene.create_entity("torch").unwrap();
    scene
        .get_entity_mut(torch)
        .unwrap()
        .set_position(300.0, 200.0, 0.0)
        .unwrap();
    let camera = scene.default_camera.unwrap();
    for (id, name, value) in [
        (lamp, "light_radius", AttributeValue::Float(30.0)),
        (
            lamp,
            "light_color",
            AttributeValue::String("#ff0000".into()),
        ),
        (lamp, "light_intensity", AttributeValue::Float(2.0)),
        (torch, "light_radius", AttributeValue::Integer(10)),
        (
            camera,
            "ambient_light",
            AttributeValue::String("#333333".into()),
        ),
        (camera, "post_saturation", AttributeValue::Float(0.0)),
        (camera, "post_vignette", AttributeValue::Float(0.5)),
    ] {
        let entity = scene.get_entity_mut(id).unwrap();
        entity.set_or_create_attribute(name, value).unwrap();
    }
    let queue = renderer.render(&scene);
    assert_eq!(
        renderer.scene_effects(&scene, &queue),
        Default::default(),
        "only the GPU renderer draws them"
    );

    let format = eframe::wgpu::TextureFormat::Bgra8Unorm;
    renderer.set_gpu(Some(GpuTarget::new(format)));
    assert!(renderer.has_gpu());
    let effects = renderer.scene_effects(&scene, &queue);
    let lighting = effects.lighting.clone().unwrap();
    assert_eq!(lighting.ambient, [0.2; 3]);
    assert_eq!(
        lighting.lights,
        vec![
            Light {
                center: (102.0, 52.0),
                radius: 30.0,
                color: [2.0, 0.0, 0.0],
                outline: None,
            },
            Light {
                center: (300.0, 200.0),
                radius: 10.0,
                color: [1.0; 3],
                outline: None,
            },
        ]
    );
    assert_eq!(
        effects.post,
        vec![
            PostEffect::Color {
                brightness: 0.0,
                contrast: 1.0,
                saturation: 0.0
            },
            PostEffect::Vignette { strength: 0.5 },
        ]
    );
    // An empty ambient light is no lighting, without a complaint
    let mut unlit = scene.clone();
    unlit
        .get_entity_mut(camera)
        .unwrap()
        .set_or_create_attribute("ambient_light", AttributeValue::String(" ".into()))
        .unwrap();
    assert_eq!(renderer.scene_effects(&unlit, &queue).lighting, None);
    assert!(
        !rust_2d_game_engine::logger::LOGGER
            .get_console_messages()
            .iter()
            .any(|message| message.text.contains("ambient_light")),
        "reported"
    );

    // Painted, the scene goes to egui as a paint callback over its place
    let ctx = egui::Context::default();
    let clip = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(400.0, 300.0));
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let draw = SceneDraw {
            queue: &queue,
            origin: egui::pos2(10.0, 20.0),
            clip,
            effects: &effects,
            frame_scale: 1.0,
            time: 0.0,
        };
        renderer.paint_scene(ui.painter(), &draw);
    });
    output.textures_delta.clear();
    match &output.shapes[..] {
        [shape] => match &shape.shape {
            egui::Shape::Callback(callback) => assert_eq!(callback.rect, clip),
            other => panic!("a paint callback: {:?}", other),
        },
        other => panic!("one shape: {:?}", other),
    }
}

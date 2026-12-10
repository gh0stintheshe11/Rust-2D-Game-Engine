//! Frame-time benchmark: how long the engine spends per frame on scenes of
//! growing size, headless (no window or GPU).
//!
//! ```text
//! cargo bench --bench frame              # every scenario
//! cargo bench --bench frame -- sprites   # scenarios whose name contains "sprites"
//! ```
//!
//! "tick" is `GameRuntime::tick` (scripts, physics, collision hooks,
//! animations); "paint" is `GameRuntime::paint` into an egui frame plus
//! tessellating its shapes into meshes, the CPU side of drawing. At 60 fps a
//! frame has 16.7 ms for both, and for the GPU.
//!
//! With `FRAME_BENCH_GPU=1`, "paint" is the GPU renderer's CPU side instead
//! (building the frame wgpu draws: instances, batches, lights, passes),
//! which is what the editor and exported games run; the GPU's own work isn't
//! measured.

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::render::RenderEngine;
use rust_2d_game_engine::runtime::{CameraMode, GameRuntime};
use rust_2d_game_engine::scene::{AttributeValue, PhysicsProperties, Scene, SceneManager};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use uuid::Uuid;

const FRAME: f32 = 1.0 / 60.0;
const WARMUP_FRAMES: usize = 150;
const MEASURED_FRAMES: usize = 240;
const SIZES: [usize; 4] = [100, 500, 1000, 2000];
/// The camera frame (and the viewport it's painted into)
const VIEW: (f32, f32) = (1280.0, 720.0);

struct Scenario {
    name: &'static str,
    description: &'static str,
    build: fn(&mut Scene, &Assets, usize),
}

/// Files the scenarios share.
struct Assets {
    image: PathBuf,
    tileset: PathBuf,
    idle_script: PathBuf,
    busy_script: PathBuf,
    bullet_script: PathBuf,
    spawner_script: PathBuf,
    widgets_script: PathBuf,
    walker_script: PathBuf,
    sway_script: PathBuf,
}

impl Assets {
    fn create(dir: &Path) -> Self {
        std::fs::create_dir_all(dir).unwrap();
        let image = dir.join("box.png");
        image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 120, 40, 255]))
            .save(&image)
            .unwrap();
        // Two 16 x 16 tiles
        let tileset = dir.join("tiles.png");
        image::RgbaImage::from_fn(32, 16, |x, _| {
            image::Rgba(if x < 16 {
                [90, 160, 60, 255]
            } else {
                [120, 90, 60, 255]
            })
        })
        .save(&tileset)
        .unwrap();
        let idle_script = dir.join("idle.lua");
        std::fs::write(&idle_script, "function update(scene_id, entity_id) end\n").unwrap();
        // Typical per-frame logic: read attributes, steer, write one back
        let busy_script = dir.join("busy.lua");
        std::fs::write(
            &busy_script,
            r#"
function update(scene_id, entity_id)
    local x = get_attribute(scene_id, entity_id, "x")
    local speed = get_attribute(scene_id, entity_id, "speed")
    if x > 1200 then
        set_velocity(entity_id, -speed, 0)
    elseif x < 40 then
        set_velocity(entity_id, speed, 0)
    end
    set_attribute(scene_id, entity_id, "age", get_attribute(scene_id, entity_id, "age") + delta_time)
end
"#,
        )
        .unwrap();
        // Bullets fly right and are removed once off screen
        let bullet_script = dir.join("bullet.lua");
        std::fs::write(
            &bullet_script,
            r#"
function init(scene_id, entity_id)
    set_velocity(entity_id, 600, 0)
end
function update(scene_id, entity_id)
    if get_attribute(scene_id, entity_id, "x") > 1300 then
        remove_entity(scene_id, entity_id)
    end
end
"#,
        )
        .unwrap();
        // Spawns `rate` bullets per frame (an attribute)
        let spawner_script = dir.join("spawner.lua");
        std::fs::write(
            &spawner_script,
            r#"
function update(scene_id, entity_id)
    local rate = get_attribute(scene_id, entity_id, "rate")
    for i = 1, rate do
        spawn(scene_id, "bullet", 0, math.random(20, 680))
    end
end
"#,
        )
        .unwrap();
        // Draws `widgets` widgets (an attribute) every frame in ten columns
        // of a row: labels, buttons, sliders, checkboxes and lists by turns
        // Walks back and forth, turning at walls: a character's script
        let walker_script = dir.join("walker.lua");
        std::fs::write(
            &walker_script,
            r#"
function update(scene_id, entity_id)
    self.speed = self.speed or 120
    if is_on_wall(entity_id) then
        self.speed = -self.speed
    end
    local _, vy = get_velocity(entity_id)
    set_velocity(entity_id, self.speed, vy)
end
"#,
        )
        .unwrap();
        // Sways the camera 300 px to either side of where it starts
        let sway_script = dir.join("sway.lua");
        std::fs::write(
            &sway_script,
            r#"
local time = 0
function update(scene_id, entity_id)
    time = time + delta_time
    set_attribute(scene_id, get_camera(scene_id), "x", 640 + 300 * math.sin(time))
end
"#,
        )
        .unwrap();
        let widgets_script = dir.join("widgets.lua");
        std::fs::write(
            &widgets_script,
            r#"
local items = {}
for i = 1, 50 do items[i] = "Item " .. i end
local values = {}
function update(scene_id, entity_id)
    local count = get_attribute(scene_id, entity_id, "widgets")
    local per_column = math.ceil(count / 10)
    local drawn = 0
    ui_layout(10, 10, 1260, {direction = "row", columns = 10})
    for column = 1, 10 do
        ui_layout({spacing = 1})
        for row = 1, per_column do
            if drawn == count then break end
            drawn = drawn + 1
            local id = "w" .. drawn
            local kind = drawn % 5
            if kind == 0 then
                label("Label " .. drawn, {height = 2, size = 2})
            elseif kind == 1 then
                button("Button " .. drawn, {height = 2, size = 2})
            elseif kind == 2 then
                values[id] = slider(id, values[id] or 0.5, {height = 2})
            elseif kind == 3 then
                values[id] = checkbox(id, "Check", values[id] or false, {height = 2, size = 2})
            else
                values[id] = list(id, items, values[id], {height = 2, size = 2, row_height = 1})
            end
        end
        ui_end()
    end
    ui_end()
end
"#,
        )
        .unwrap();
        Self {
            image,
            tileset,
            idle_script,
            busy_script,
            bullet_script,
            spawner_script,
            widgets_script,
            walker_script,
            sway_script,
        }
    }
}

/// Grid positions inside the view for `count` things.
fn grid(index: usize, count: usize) -> (f32, f32) {
    let columns = ((count as f32).sqrt().ceil() as usize).max(1);
    let (column, row) = (index % columns, index / columns);
    let step_x = (VIEW.0 - 80.0) / columns as f32;
    let step_y = (VIEW.1 - 160.0) / columns as f32;
    (40.0 + column as f32 * step_x, 40.0 + row as f32 * step_y)
}

fn sprite(scene: &mut Scene, assets: &Assets, position: (f32, f32)) -> Uuid {
    let id = scene.create_entity("thing").unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    entity.set_position(position.0, position.1, 0.0).unwrap();
    entity.add_image(assets.image.clone()).unwrap();
    id
}

fn moving_body(scene: &mut Scene, assets: &Assets, position: (f32, f32)) -> Uuid {
    let props = PhysicsProperties {
        is_movable: true,
        affected_by_gravity: false,
        has_collision: false,
        ..Default::default()
    };
    let id = scene
        .create_physical_entity("mover", (position.0, position.1, 0.0), props)
        .unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    entity.add_image(assets.image.clone()).unwrap();
    for (name, value) in [
        ("speed", AttributeValue::Float(80.0)),
        ("age", AttributeValue::Float(0.0)),
    ] {
        entity.set_or_create_attribute(name, value).unwrap();
    }
    id
}

const SCENARIOS: &[Scenario] = &[
    Scenario {
        name: "sprites",
        description: "static sprites, no scripts or physics",
        build: |scene, assets, count| {
            for i in 0..count {
                sprite(scene, assets, grid(i, count));
            }
        },
    },
    Scenario {
        name: "scripts_idle",
        description: "sprites whose script has an empty update()",
        build: |scene, assets, count| {
            for i in 0..count {
                let id = sprite(scene, assets, grid(i, count));
                let entity = scene.get_entity_mut(id).unwrap();
                entity.set_script(assets.idle_script.clone()).unwrap();
            }
        },
    },
    Scenario {
        name: "scripts_busy",
        description: "moving bodies whose update() reads and writes attributes",
        build: |scene, assets, count| {
            for i in 0..count {
                let id = moving_body(scene, assets, grid(i, count));
                let entity = scene.get_entity_mut(id).unwrap();
                entity.set_script(assets.busy_script.clone()).unwrap();
            }
        },
    },
    Scenario {
        name: "physics_pile",
        description: "falling boxes piling up in a container",
        build: |scene, assets, count| {
            let wall = |scene: &mut Scene, x: f32, y: f32, w: f32, h: f32| {
                let id = scene
                    .create_physical_entity("wall", (x, y, 0.0), PhysicsProperties::default())
                    .unwrap();
                let entity = scene.get_entity_mut(id).unwrap();
                for (name, value) in [("collider_width", w), ("collider_height", h)] {
                    entity
                        .set_or_create_attribute(name, AttributeValue::Float(value))
                        .unwrap();
                }
            };
            wall(scene, 0.0, VIEW.1 - 20.0, VIEW.0, 20.0);
            wall(scene, 0.0, -2000.0, 20.0, 2000.0 + VIEW.1);
            wall(scene, VIEW.0 - 20.0, -2000.0, 20.0, 2000.0 + VIEW.1);
            let props = PhysicsProperties {
                is_movable: true,
                affected_by_gravity: true,
                has_collision: true,
                ..Default::default()
            };
            for i in 0..count {
                let (x, y) = grid(i, count);
                let id = scene
                    .create_physical_entity("box", (x, y - 400.0, 0.0), props.clone())
                    .unwrap();
                scene
                    .get_entity_mut(id)
                    .unwrap()
                    .add_image(assets.image.clone())
                    .unwrap();
            }
        },
    },
    Scenario {
        name: "tilemap",
        description: "a tilemap of 10 tiles per entity, wider than the view, and a box per 10 tiles falling on it",
        build: |scene, assets, count| {
            // 20 rows of 16 px from y = 400 to 720; as many columns as needed
            let rows = 20;
            let columns = (count * 10 / rows).max(1) as i32;
            let mut map =
                rust_2d_game_engine::scene::Tilemap::new(assets.tileset.clone(), (16, 16));
            for row in 0..rows as i32 {
                for column in 0..columns {
                    map.set(column, row, Some(u32::from(row > 0))).unwrap();
                }
            }
            let ground = scene
                .create_physical_entity("ground", (0.0, 400.0, 0.0), PhysicsProperties::default())
                .unwrap();
            scene.get_entity_mut(ground).unwrap().tilemap = Some(Box::new(map));
            let props = PhysicsProperties {
                is_movable: true,
                affected_by_gravity: true,
                has_collision: true,
                ..Default::default()
            };
            let boxes = (count / 10).max(1);
            for i in 0..boxes {
                let (x, y) = grid(i, boxes);
                let id = scene
                    .create_physical_entity("box", (x, y * 0.5, 1.0), props.clone())
                    .unwrap();
                scene
                    .get_entity_mut(id)
                    .unwrap()
                    .add_image(assets.image.clone())
                    .unwrap();
            }
        },
    },
    Scenario {
        name: "characters",
        description: "a character (is_character) per 10 entities walking on a tilemap with slopes between walls, turning at them",
        build: |scene, assets, count| {
            // The ground: a row of 16 px tiles at y = 640, a 45° slope up
            // and down every 20 columns, and walls at both ends
            let columns = count.clamp(40, 1000) as i32;
            let mut map =
                rust_2d_game_engine::scene::Tilemap::new(assets.tileset.clone(), (16, 16));
            map.set_tile_collision(1, rust_2d_game_engine::scene::TileCollision::SlopeUpRight);
            for column in 0..columns {
                map.set(column, 40, Some(0)).unwrap();
                if column % 20 == 10 {
                    map.set(column, 39, Some(1)).unwrap();
                    map.set(column + 1, 39, Some(0)).unwrap();
                }
            }
            for row in 30..40 {
                map.set(-1, row, Some(0)).unwrap();
                map.set(columns, row, Some(0)).unwrap();
            }
            let ground = scene
                .create_physical_entity("ground", (0.0, 0.0, 0.0), PhysicsProperties::default())
                .unwrap();
            scene.get_entity_mut(ground).unwrap().tilemap = Some(Box::new(map));
            let props = PhysicsProperties {
                affected_by_gravity: true,
                has_collision: true,
                ..Default::default()
            };
            let walkers = (count / 10).max(1);
            for i in 0..walkers {
                let x = 20.0 + (columns as f32 * 16.0 - 60.0) * i as f32 / walkers as f32;
                let id = scene
                    .create_physical_entity("walker", (x, 600.0, 1.0), props.clone())
                    .unwrap();
                let entity = scene.get_entity_mut(id).unwrap();
                entity.add_image(assets.image.clone()).unwrap();
                entity
                    .set_or_create_attribute("is_character", AttributeValue::Boolean(true))
                    .unwrap();
                entity.set_script(assets.walker_script.clone()).unwrap();
            }
        },
    },
    Scenario {
        name: "parallax",
        description: "sprites under four parallax layers (0.25 to 1), each with a strip repeated across the view, the camera swaying",
        build: |scene, assets, count| {
            let layers: Vec<Uuid> = [0.25, 0.5, 0.75, 1.0]
                .into_iter()
                .enumerate()
                .map(|(i, parallax)| {
                    let id = scene.create_entity(&format!("layer {}", i)).unwrap();
                    let entity = scene.get_entity_mut(id).unwrap();
                    entity.set_position(0.0, 0.0, i as f32).unwrap();
                    entity
                        .set_or_create_attribute("parallax", AttributeValue::Float(parallax))
                        .unwrap();
                    id
                })
                .collect();
            for (i, layer) in layers.iter().enumerate() {
                let strip = sprite(scene, assets, (0.0, VIEW.1 - 40.0 * (i + 1) as f32));
                scene
                    .get_entity_mut(strip)
                    .unwrap()
                    .set_or_create_attribute("repeat_x", AttributeValue::Boolean(true))
                    .unwrap();
                scene.set_parent(strip, Some(*layer)).unwrap();
            }
            for i in 0..count {
                let id = sprite(scene, assets, grid(i, count));
                scene
                    .set_parent(id, Some(layers[i % layers.len()]))
                    .unwrap();
            }
            let camera_man = scene.create_entity("camera man").unwrap();
            scene
                .get_entity_mut(camera_man)
                .unwrap()
                .set_script(assets.sway_script.clone())
                .unwrap();
        },
    },
    Scenario {
        name: "shadows",
        description: "a light per 100 entities (4 at least) over a tilemap of 10 tiles per entity and a crate per 10, all casting shadows (lights are drawn by the GPU renderer: run with FRAME_BENCH_GPU=1)",
        build: |scene, assets, count| {
            let camera = scene.default_camera.unwrap();
            scene
                .get_entity_mut(camera)
                .unwrap()
                .set_or_create_attribute("ambient_light", AttributeValue::String("#202030".into()))
                .unwrap();
            // The ground: 20 rows of 16 px from y = 400, with a gap every 8
            // columns, and steps up every 13
            let rows = 20;
            let columns = (count * 10 / rows).max(1) as i32;
            let mut map =
                rust_2d_game_engine::scene::Tilemap::new(assets.tileset.clone(), (16, 16));
            for column in 0..columns {
                if column % 8 == 7 {
                    continue;
                }
                let top = if column % 13 < 4 { -2 } else { 0 };
                for row in top..rows as i32 {
                    map.set(column, row, Some(u32::from(row > top))).unwrap();
                }
            }
            let ground = scene.create_entity("ground").unwrap();
            let entity = scene.get_entity_mut(ground).unwrap();
            entity.set_position(0.0, 400.0, 0.0).unwrap();
            entity
                .set_or_create_attribute("casts_shadow", AttributeValue::Boolean(true))
                .unwrap();
            entity.tilemap = Some(Box::new(map));
            let crates = (count / 10).max(1);
            for i in 0..crates {
                let (x, y) = grid(i, crates);
                let id = sprite(scene, assets, (x, y * 0.5));
                scene
                    .get_entity_mut(id)
                    .unwrap()
                    .set_or_create_attribute("casts_shadow", AttributeValue::Boolean(true))
                    .unwrap();
            }
            let lights = (count / 100).max(4);
            for i in 0..lights {
                let (x, y) = grid(i, lights);
                let id = scene.create_entity("lantern").unwrap();
                let entity = scene.get_entity_mut(id).unwrap();
                entity.set_position(x + 20.0, y * 0.6 + 20.0, 1.0).unwrap();
                entity
                    .set_or_create_attribute("light_radius", AttributeValue::Float(200.0))
                    .unwrap();
            }
        },
    },
    Scenario {
        name: "particles",
        description: "emitters keeping about five particles per entity alive (10,000 at 2000)",
        build: |scene, _assets, count| {
            let emitters = (count / 200).max(1);
            // Each particle lives a second: the rates add up to the count
            let settings = rust_2d_game_engine::render::ParticleSettings {
                rate: (count * 5) as f32 / emitters as f32,
                lifetime: 1.0,
                variation: 0.0,
                spread: 360.0,
                velocity: (0.0, -60.0),
                gravity: (0.0, 0.0),
                ..Default::default()
            };
            for i in 0..emitters {
                let (x, y) = grid(i, emitters);
                let id = scene.create_entity("emitter").unwrap();
                let entity = scene.get_entity_mut(id).unwrap();
                entity.set_position(x + 40.0, y + 100.0, 0.0).unwrap();
                for (name, value) in settings.attributes() {
                    entity.set_or_create_attribute(name, value).unwrap();
                }
            }
        },
    },
    Scenario {
        name: "spawn_bullets",
        description: "bullets spawned from a template and removed off screen, about this many alive",
        build: |scene, assets, count| {
            // The template flies off and is removed too; spawn() copies it as
            // it was when the game started
            let template = moving_body(scene, assets, (-100.0, -100.0));
            let entity = scene.get_entity_mut(template).unwrap();
            entity.change_entity_name("bullet").unwrap();
            entity.set_script(assets.bullet_script.clone()).unwrap();
            // A bullet lives 1300 / 600 s, about 130 frames
            let rate = (count / 130).max(1) as i32;
            let spawner = scene.create_entity("spawner").unwrap();
            let entity = scene.get_entity_mut(spawner).unwrap();
            entity.set_script(assets.spawner_script.clone()).unwrap();
            entity
                .set_or_create_attribute("rate", AttributeValue::Integer(rate))
                .unwrap();
        },
    },
    Scenario {
        name: "ui_widgets",
        description: "this many widgets drawn by a script every frame, in layouts",
        build: |scene, assets, count| {
            let id = scene.create_entity("menu").unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            entity.set_script(assets.widgets_script.clone()).unwrap();
            entity
                .set_or_create_attribute("widgets", AttributeValue::Integer(count as i32))
                .unwrap();
        },
    },
];

struct Timings {
    tick: Vec<Duration>,
    paint: Vec<Duration>,
}

fn stats(samples: &[Duration]) -> (f64, f64) {
    let ms = |d: &Duration| d.as_secs_f64() * 1000.0;
    let mean = samples.iter().map(ms).sum::<f64>() / samples.len() as f64;
    let max = samples.iter().map(ms).fold(0.0, f64::max);
    (mean, max)
}

fn run(scenario: &Scenario, assets: &Assets, count: usize) -> Timings {
    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("bench").unwrap();
    manager.set_active_scene(scene_id).unwrap();
    {
        let scene = manager.get_scene_mut(scene_id).unwrap();
        let camera = scene.default_camera.unwrap();
        let camera = scene.get_entity_mut(camera).unwrap();
        camera
            .set_position(VIEW.0 / 2.0, VIEW.1 / 2.0, 0.0)
            .unwrap();
        camera.set_camera_size(VIEW.0, VIEW.1).unwrap();
        (scenario.build)(scene, assets, count);
    }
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
    runtime.set_camera_mode(CameraMode::Game);
    if std::env::var_os("FRAME_BENCH_GPU").is_some() {
        runtime.set_gpu(Some(rust_2d_game_engine::render::GpuTarget::new(
            eframe::wgpu::TextureFormat::Bgra8Unorm,
        )));
    }
    runtime.run().unwrap();

    let ctx = egui::Context::default();
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(VIEW.0, VIEW.1));
    let mut timings = Timings {
        tick: Vec::with_capacity(MEASURED_FRAMES),
        paint: Vec::with_capacity(MEASURED_FRAMES),
    };
    for frame in 0..WARMUP_FRAMES + MEASURED_FRAMES {
        let start = Instant::now();
        runtime.tick(FRAME);
        let tick = start.elapsed();

        let start = Instant::now();
        let input = egui::RawInput {
            screen_rect: Some(viewport),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| runtime.paint(ui, viewport));
        let meshes = ctx.tessellate(std::mem::take(&mut output.shapes), 1.0);
        std::hint::black_box(meshes);
        output.textures_delta.clear();
        let paint = start.elapsed();

        if frame >= WARMUP_FRAMES {
            timings.tick.push(tick);
            timings.paint.push(paint);
        }
    }
    runtime.reset();
    timings
}

fn main() {
    // `cargo bench` passes --bench; any other argument filters scenarios
    let filter: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with("--"))
        .collect();
    let dir = std::env::temp_dir().join(format!("rust2d_bench_{}", Uuid::new_v4()));
    let assets = Assets::create(&dir);

    println!(
        "{:<14} {:>8}  {:>17}  {:>17}",
        "scenario", "entities", "tick ms mean/max", "paint ms mean/max"
    );
    for scenario in SCENARIOS {
        if !filter.is_empty() && !filter.iter().any(|f| scenario.name.contains(f.as_str())) {
            continue;
        }
        for count in SIZES {
            let timings = run(scenario, &assets, count);
            let (tick_mean, tick_max) = stats(&timings.tick);
            let (paint_mean, paint_max) = stats(&timings.paint);
            println!(
                "{:<14} {:>8}  {:>8.3} {:>8.3}  {:>8.3} {:>8.3}",
                scenario.name, count, tick_mean, tick_max, paint_mean, paint_max
            );
        }
        println!("  ({})", scenario.description);
    }
    let _ = std::fs::remove_dir_all(dir);
}

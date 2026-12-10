//! End-to-end tests of the Hilltop Hop demo: load the project and play it
//! through the whole update path (input, scripts, physics, particles, game
//! UI), headless.

use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::input::{GamepadAxis, GamepadButton, GamepadEvent, InputHandler};
use rust_2d_game_engine::logger::{ConsoleMessageType, LOGGER};
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::project::ProjectManager;
use rust_2d_game_engine::render::offscreen::Offscreen;
use rust_2d_game_engine::render::{HudItem, RenderEngine};
use rust_2d_game_engine::runtime::{GameRuntime, RuntimeState};
use rust_2d_game_engine::save::SaveData;
use std::path::PathBuf;
use uuid::Uuid;

const FRAME: f32 = 1.0 / 60.0;
/// Where the player stands at the start: on the ground, column 3 (its feet
/// 2 px over it: see HOVER in player.lua)
const START: (f32, f32) = (98.0, 372.0);
const TILE: f32 = 32.0;

fn demo_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("demo/hilltop_hop")
}

/// The demo running through `GameRuntime::update` in a 960 x 540 view,
/// with its save data in memory.
struct Game {
    runtime: GameRuntime,
    ctx: egui::Context,
    /// Draws every frame as a window would, for screenshots
    offscreen: Option<Offscreen>,
    /// The last frame `offscreen` drew
    last_frame: Option<image::RgbaImage>,
}

impl Game {
    fn new() -> Self {
        Self::with_audio(AudioEngine::new())
    }

    /// The demo playing through `audio` (an offline engine, to see what it
    /// plays).
    fn with_audio(audio: AudioEngine) -> Self {
        Self::start(audio, None)
    }

    /// The demo drawn by `offscreen`, every frame, with the GPU renderer.
    fn drawn(offscreen: Offscreen) -> Self {
        Self::start(AudioEngine::new(), Some(offscreen))
    }

    fn start(audio: AudioEngine, offscreen: Option<Offscreen>) -> Self {
        let project = ProjectManager::load_project_full(&demo_dir()).expect("the demo loads");
        ProjectManager::set_project_path(demo_dir().to_string_lossy().into_owned());
        let mut runtime = GameRuntime::new(
            project.scene_manager,
            PhysicsEngine::new(),
            RenderEngine::new(),
            InputHandler::new(),
            audio,
            60,
        );
        runtime.set_save_data(SaveData::in_memory());
        runtime.set_global_scripts(project.metadata.global_script_paths());
        runtime.set_input_actions(project.metadata.input_actions);
        if let Some(offscreen) = &offscreen {
            runtime.set_gpu(Some(offscreen.target()));
        }
        runtime.run().expect("the demo starts");
        let mut game = Self {
            runtime,
            ctx: egui::Context::default(),
            offscreen,
            last_frame: None,
        };
        game.frames(2);
        game
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 540.0),
            )),
            ..Default::default()
        };
        let runtime = &mut self.runtime;
        let mut output = self.ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            runtime.update(&ctx, ui, ui.max_rect());
        });
        match &mut self.offscreen {
            Some(offscreen) => {
                self.last_frame = Some(offscreen.draw(&self.ctx, output, [960, 540]));
            }
            None => output.textures_delta.clear(),
        }
    }

    /// Save the last frame drawn as `<name>.png` in `dir`.
    fn save(&self, dir: &std::path::Path, name: &str) {
        let frame = self.last_frame.as_ref().expect("frames are drawn");
        frame.save(dir.join(format!("{}.png", name))).unwrap();
    }

    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(Vec::new());
        }
    }

    fn key(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Press and release a key.
    fn tap(&mut self, key: egui::Key) {
        self.frame(vec![Self::key(key, true)]);
        self.frame(vec![Self::key(key, false)]);
    }

    /// Hold a key down for a while.
    fn hold(&mut self, key: egui::Key, seconds: f32) {
        self.frame(vec![Self::key(key, true)]);
        self.frames((seconds / FRAME) as usize);
        self.frame(vec![Self::key(key, false)]);
    }

    fn scene_name(&self) -> String {
        let manager = self.runtime.get_scene_manager();
        manager.get_active_scene().unwrap().name.clone()
    }

    fn scene_id(&self) -> Uuid {
        self.runtime.get_scene_manager().active_scene.unwrap()
    }

    fn entity(&self, name: &str) -> Uuid {
        let manager = self.runtime.get_scene_manager();
        let scene = manager.get_active_scene().unwrap();
        scene
            .entities
            .values()
            .find(|entity| entity.name == name)
            .unwrap_or_else(|| panic!("no entity named {}", name))
            .id
    }

    /// Where an entity of the level is: its x / y.
    fn position(&self, id: Uuid) -> (f32, f32) {
        let manager = self.runtime.get_scene_manager();
        let entity = manager.get_active_scene().unwrap().get_entity(id).unwrap();
        (entity.get_x(), entity.get_y())
    }

    /// Where an entity of the level is in the world (a child's x / y are
    /// its parent's plus its own).
    fn world_position(&self, id: Uuid) -> (f32, f32) {
        let manager = self.runtime.get_scene_manager();
        let world = manager
            .get_active_scene()
            .unwrap()
            .world_transform(id)
            .unwrap();
        (world.x, world.y)
    }

    /// Where an entity of the level is drawn, in the camera's frame: as the
    /// game draws it, a parallax layer moved from where it's placed (the
    /// level places the frame's top-left corner at the world's origin).
    fn drawn_position(&self, id: Uuid) -> (f32, f32) {
        let manager = self.runtime.get_scene_manager();
        let scene = manager.get_active_scene().unwrap();
        let mut renderer = RenderEngine::new();
        renderer.update_viewport_size(960.0, 540.0);
        renderer.camera = rust_2d_game_engine::render::game_view(scene, (960.0, 540.0))
            .unwrap()
            .camera;
        renderer.set_parallax_origin(Some((0.0, 0.0)));
        let queue = renderer.render(scene);
        let entry = queue.iter().find(|entry| entry.entity_id == id);
        entry.expect("drawn").screen_pos
    }

    /// The middle of the camera's frame.
    fn camera(&self) -> (f32, f32) {
        let camera = self
            .runtime
            .get_scene_manager()
            .get_active_scene()
            .unwrap()
            .default_camera;
        self.position(camera.unwrap())
    }

    fn player(&self) -> (f32, f32) {
        let player = self.entity("player");
        let manager = self.runtime.get_scene_manager();
        let entity = manager
            .get_active_scene()
            .unwrap()
            .get_entity(player)
            .unwrap();
        (entity.get_x(), entity.get_y())
    }

    fn lua<T: mlua::FromLuaMulti>(&self, code: &str) -> T {
        self.runtime.scripting().lua().load(code).eval().unwrap()
    }

    fn state(&self, key: &str) -> f64 {
        self.lua(&format!("return script_state.state.{}", key))
    }

    fn flag(&self, key: &str) -> bool {
        self.lua(&format!("return script_state.state.{} == true", key))
    }

    /// Put the player somewhere, at rest.
    fn teleport(&mut self, x: f32, y: f32) {
        let code = format!(
            "set_position('{}', '{}', {}, {}) set_velocity('{}', 0, 0)",
            self.scene_id(),
            self.entity("player"),
            x,
            y,
            self.entity("player"),
        );
        self.runtime.scripting().lua().load(&code).exec().unwrap();
    }

    /// The widgets' texts drawn this frame (labels, buttons, a dropdown's
    /// choice and open list).
    fn labels(&self) -> Vec<String> {
        let hud = self.runtime.scripting().hud();
        hud.iter()
            .filter_map(|item| match item {
                HudItem::Label(label) => Some(label.text.clone()),
                HudItem::Button(button) => Some(button.label.clone()),
                _ => None,
            })
            .collect()
    }

    /// A float attribute of an entity of the active scene.
    fn float(&self, id: Uuid, name: &str) -> f32 {
        let manager = self.runtime.get_scene_manager();
        let entity = manager.get_active_scene().unwrap().get_entity(id).unwrap();
        entity.get_float(name).unwrap_or(0.0)
    }

    fn texts(&self) -> Vec<String> {
        let texts = self.runtime.scripting().hud_texts();
        texts.into_iter().map(|text| text.text).collect()
    }

    /// Texts the scripts drew in the world this frame.
    fn world_texts(&self) -> Vec<String> {
        let scripting = self.runtime.scripting();
        let drawings = scripting.world_drawings();
        drawings
            .iter()
            .filter_map(|item| match item {
                HudItem::Text(text) => Some(text.text.clone()),
                _ => None,
            })
            .collect()
    }

    /// From the title screen into the level (through a half-second fade),
    /// settled on the ground.
    fn start_level(&mut self) {
        assert_eq!(self.scene_name(), "title");
        self.tap(egui::Key::Space);
        self.frames(15);
        assert_eq!(self.scene_name(), "level");
        self.frames(30);
    }
}

fn close(actual: f32, expected: f32, within: f32) -> bool {
    (actual - expected).abs() <= within
}

fn script_errors() -> Vec<String> {
    LOGGER
        .get_console_messages()
        .into_iter()
        .filter(|message| message.message_type == ConsoleMessageType::Error)
        .map(|message| message.text)
        .collect()
}

#[test]
fn test_every_asset_exists() {
    let project = ProjectManager::load_project_full(&demo_dir()).unwrap();
    for scene in project.scene_manager.scenes.values() {
        for entity in scene.entities.values() {
            let paths = entity
                .images
                .iter()
                .chain(&entity.scripts)
                .chain(entity.tilemap.iter().map(|map| &map.tileset));
            for path in paths {
                assert!(
                    path.is_file(),
                    "{}: missing {}",
                    entity.name,
                    path.display()
                );
            }
        }
    }
    // Animated tiles show tiles the tileset has
    for scene in project.scene_manager.scenes.values() {
        for map in scene
            .entities
            .values()
            .filter_map(|entity| entity.tilemap.as_ref())
        {
            let (width, height) = image::image_dimensions(&map.tileset).unwrap();
            let tiles = (width / map.tile_size.0) * (height / map.tile_size.1);
            for (tile, animation) in map.tile_animations() {
                assert!(
                    animation.frames().iter().all(|frame| *frame < tiles),
                    "tile {}",
                    tile
                );
            }
        }
    }
    for sound in ["jump", "gem", "hurt", "brick", "checkpoint", "win"] {
        let path = demo_dir().join(format!("assets/sounds/{}.wav", sound));
        assert!(path.is_file(), "missing {}", path.display());
    }
}

#[test]
fn test_the_ground_is_laid_out_as_its_terrain_would_be() {
    let project = ProjectManager::load_project_full(&demo_dir()).unwrap();
    let level = project
        .scene_manager
        .scenes
        .values()
        .find(|scene| scene.name == "level")
        .unwrap();
    let mut map = *level
        .entities
        .values()
        .find(|entity| entity.name == "ground")
        .and_then(|entity| entity.tilemap.clone())
        .unwrap();
    let terrain = map.terrain_index("ground").expect("the ground terrain");
    // Grass and dirt, as painted by hand: fitting them again changes nothing
    let cells: Vec<(i32, i32)> = map
        .tiles()
        .filter(|(_, tile)| map.tile_terrain(*tile).is_some())
        .map(|(cell, _)| cell)
        .collect();
    assert!(cells.len() > 300, "{} cells of ground", cells.len());
    assert_eq!(map.paint_terrain(&cells, Some(terrain)), Ok(Vec::new()));
    // A new ledge up in the sky: grass on top, dirt under it
    map.fill_rect_terrain((5, 7), (3, 4), Some(terrain))
        .unwrap();
    let ledge: Vec<Option<u32>> = (3..=4)
        .flat_map(|row| (5..=7).map(move |column| (column, row)))
        .map(|(column, row)| map.get(column, row))
        .collect();
    assert_eq!(
        ledge,
        [Some(0); 3]
            .into_iter()
            .chain([Some(1); 3])
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_running_jumping_collecting_and_falling() {
    let mut game = Game::new();
    assert!(game.texts().contains(&"Hilltop Hop".to_string()));
    game.start_level();
    let (x, y) = game.player();
    assert!(
        close(x, START.0, 1.0) && close(y, START.1, 2.0),
        "on the ground: ({}, {})",
        x,
        y
    );
    assert_eq!((game.state("lives"), game.state("gems")), (3.0, 0.0));
    // The gems counted by their tag
    assert!(game.texts().contains(&"0 / 15".to_string()));

    // Gems bob (a tween going back and forth)
    let gem_heights = |game: &Game| -> Vec<f32> {
        let manager = game.runtime.get_scene_manager();
        let scene = manager.get_active_scene().unwrap();
        let mut heights: Vec<(uuid::Uuid, f32)> = scene
            .entities
            .values()
            .filter(|entity| entity.name == "gem")
            .map(|entity| (entity.id, entity.get_y()))
            .collect();
        heights.sort_by_key(|(id, _)| *id);
        heights.into_iter().map(|(_, y)| y).collect()
    };
    let before = gem_heights(&game);
    game.frames(20);
    let after = gem_heights(&game);
    assert_eq!(before.len(), after.len());
    assert!(
        before.iter().zip(&after).all(|(b, a)| (b - a).abs() <= 6.0)
            && before.iter().zip(&after).any(|(b, a)| b != a),
        "{:?} -> {:?}",
        before,
        after
    );

    // Running right picks up the first gem, on the ground at column 8
    game.hold(egui::Key::ArrowRight, 0.8);
    let (x, _) = game.player();
    assert!(x > START.0 + 150.0, "ran to x = {}", x);
    // The camera followed, a little behind, but not past the level's left
    // end (its frame is 960 wide); the sky, under it, came along
    let camera = game.camera();
    let expected = (x + 14.0).max(480.0);
    assert!(
        (camera.0 - expected).abs() < 60.0,
        "{:?} for x = {}",
        camera,
        x
    );
    assert_eq!(camera.1, 270.0, "the level is as high as the view");
    let sky = game.world_position(game.entity("sky"));
    assert_eq!(sky, (camera.0 - 480.0, camera.1 - 270.0));
    // The hills, a parallax layer, came half as far
    let hills = game.drawn_position(game.entity("hills"));
    assert!(
        (hills.0 + (camera.0 - 480.0) * 0.5).abs() < 0.01 && hills.1 == 240.0,
        "{:?} for the camera at {:?}",
        hills,
        camera
    );
    assert_eq!(game.world_position(game.entity("hills")), (0.0, 240.0));
    assert_eq!(game.state("gems"), 1.0);
    assert!(
        game.runtime.render_engine().particle_count() > 0,
        "sparkles"
    );

    // Jumping leaves the ground, and lands back on it; a tap is a short hop
    game.frames(30);
    game.frame(vec![Game::key(egui::Key::Space, true)]);
    game.frames(10);
    let (_, airborne) = game.player();
    assert!(airborne < START.1 - 60.0, "jumped to y = {}", airborne);
    game.frame(vec![Game::key(egui::Key::Space, false)]);
    game.frames(60);
    assert!(
        close(game.player().1, START.1, 2.0),
        "landed at y = {}",
        game.player().1
    );
    game.tap(egui::Key::Space);
    game.frames(10);
    let (_, hop) = game.player();
    assert!(
        hop > START.1 - 40.0 && hop < START.1 - 5.0,
        "hopped to y = {}",
        hop
    );
    game.frames(60);
    assert!(
        close(game.player().1, START.1, 2.0),
        "landed at y = {}",
        game.player().1
    );

    // Running on falls into the first pit: a heart less, back at the start
    game.hold(egui::Key::ArrowRight, 1.2);
    game.frames(60);
    assert_eq!(game.state("lives"), 2.0);
    let (x, _) = game.player();
    assert!(close(x, START.0, 1.0), "back at the start: x = {}", x);
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_bricks_break_from_below() {
    let mut game = Game::new();
    game.start_level();
    // Under the brick at column 28, row 9
    game.teleport(28.0 * TILE + 2.0, START.1);
    game.frames(10);
    let brick: Option<u32> = game.lua(&format!(
        "return get_tile('{}', '{}', 28, 9)",
        game.scene_id(),
        game.entity("ground")
    ));
    assert_eq!(brick, Some(3));
    game.hold(egui::Key::Space, 0.4);
    game.frames(40);
    let brick: Option<u32> = game.lua(&format!(
        "return get_tile('{}', '{}', 28, 9)",
        game.scene_id(),
        game.entity("ground")
    ));
    assert_eq!(brick, None, "broken");
    // Through the hole, to the gem above it
    game.hold(egui::Key::Space, 0.4);
    game.frames(40);
    assert_eq!(game.state("gems"), 1.0);
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_sounds_play_where_things_happen() {
    let (audio, _output) = AudioEngine::offline(
        std::num::NonZero::new(22_050).unwrap(),
        std::num::NonZero::new(2).unwrap(),
    );
    let mut game = Game::with_audio(audio);
    game.start_level();
    // Placed sounds playing: where they are, and their left and right gains
    let placed = |game: &Game| -> Vec<((f32, f32), [f32; 2])> {
        let audio = game.runtime.audio();
        audio
            .list_playing_sounds()
            .into_iter()
            .filter_map(|id| Some((audio.sound_position(id)?, audio.sound_gains(id)?)))
            .collect()
    };
    let first_gem = {
        let manager = game.runtime.get_scene_manager();
        let scene = manager.get_active_scene().unwrap();
        let gem = scene
            .entities
            .values()
            .filter(|entity| entity.tags.iter().any(|tag| tag == "gem"))
            .min_by(|a, b| a.get_x().total_cmp(&b.get_x()))
            .unwrap();
        (gem.get_x(), gem.get_y())
    };

    // The first gem's sound plays where it was: left of the middle of the
    // camera's frame, which is held at the level's left end
    game.hold(egui::Key::ArrowRight, 0.8);
    assert_eq!(game.state("gems"), 1.0);
    let sounds = placed(&game);
    // (It bobs: somewhere up or down)
    let gem = (first_gem.0 + 11.0, first_gem.1 + 13.0);
    let Some((_, [left, right])) = sounds
        .iter()
        .find(|(at, _)| at.0 == gem.0 && (at.1 - gem.1).abs() < 10.0)
    else {
        panic!("no sound at {:?}: {:?}", gem, sounds);
    };
    assert!(left > right && *right > 0.0, "{} {}", left, right);

    // A brick's, where the brick was
    game.teleport(28.0 * TILE + 2.0, START.1);
    game.frames(10);
    game.hold(egui::Key::Space, 0.4);
    let brick = (28.0 * TILE + 16.0, 9.0 * TILE + 16.0);
    assert!(
        placed(&game).iter().any(|(at, _)| *at == brick),
        "{:?}",
        placed(&game)
    );
}

#[test]
fn test_lanterns_light_the_grounds_top_at_night() {
    let mut game = Game::new();
    game.start_level();
    // Night, as the settings make it
    let camera = game
        .runtime
        .get_scene_manager()
        .get_active_scene()
        .unwrap()
        .default_camera;
    game.runtime
        .set_entity_attribute(
            camera.unwrap(),
            "ambient_light",
            rust_2d_game_engine::scene::AttributeValue::String("#262d52".into()),
        )
        .unwrap();
    // The lights as the GPU renderer draws them
    let manager = game.runtime.get_scene_manager();
    let scene = manager.get_active_scene().unwrap();
    let mut renderer = RenderEngine::new();
    renderer.update_viewport_size(960.0, 540.0);
    renderer.camera = rust_2d_game_engine::render::game_view(scene, (960.0, 540.0))
        .unwrap()
        .camera;
    renderer.set_gpu(Some(rust_2d_game_engine::render::GpuTarget::new(
        eframe::wgpu::TextureFormat::Bgra8Unorm,
    )));
    let queue = renderer.render(scene);
    let lighting = renderer.scene_effects(scene, &queue).lighting.unwrap();
    // The ground blocks the player's glow, on it: it lights the top row of
    // tiles, not the earth under it
    let (x, y) = game.player();
    let glow = lighting
        .lights
        .iter()
        .find(|light| (light.center.0 - (x + 14.0)).abs() < 2.0)
        .expect("the player's glow");
    let outline = glow.outline.as_ref().expect("the ground blocks it");
    let inside = |point: (f32, f32)| {
        let mut crossings = 0;
        for index in 0..outline.len() {
            let (a, b) = (outline[index], outline[(index + 1) % outline.len()]);
            if (a.1 > point.1) != (b.1 > point.1)
                && a.0 + (point.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) > point.0
            {
                crossings += 1;
            }
        }
        crossings % 2 == 1
    };
    // The ground's top, under the player's feet, and 1.5 tiles down
    let feet = y + 42.0;
    assert!(inside((x + 14.0, feet + 8.0)), "the top row, lit");
    assert!(!inside((x + 14.0, feet + 48.0)), "the earth, dark");
}

#[test]
fn test_down_drops_through_planks() {
    let mut game = Game::new();
    game.start_level();
    // On the planks at row 10, columns 21 to 25
    game.teleport(23.0 * TILE, 10.0 * TILE - 43.0);
    game.frames(30);
    // The camera caught up with the player (14 is half its width), nearly:
    // half a second is five times its smoothing, so 270 px are down to 2
    let camera = game.camera();
    assert!(
        (camera.0 - (23.0 * TILE + 14.0)).abs() < 3.0,
        "{:?}",
        camera
    );
    // Its feet half a pixel above it (a character's skin)
    let (_, on_plank) = game.player();
    assert!(
        close(on_plank, 10.0 * TILE - 42.5, 1.0),
        "on the plank: y = {}",
        on_plank
    );
    game.tap(egui::Key::ArrowDown);
    game.frames(60);
    assert!(
        close(game.player().1, START.1, 2.0),
        "on the ground: y = {}",
        game.player().1
    );
    // Down on solid ground does nothing
    game.tap(egui::Key::ArrowDown);
    game.frames(30);
    assert!(
        close(game.player().1, START.1, 2.0),
        "still on the ground: y = {}",
        game.player().1
    );
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_checkpoints_are_where_the_player_comes_back() {
    let mut game = Game::new();
    game.start_level();
    // The flag of the first checkpoint stands at x = 1540, on the ground
    let checkpoint = {
        let manager = game.runtime.get_scene_manager();
        let scene = manager.get_active_scene().unwrap();
        scene
            .entities
            .values()
            .find(|entity| entity.name == "checkpoint" && entity.get_x() == 1540.0)
            .expect("the first checkpoint")
            .id
    };
    let frame = |game: &Game| -> i64 {
        game.lua(&format!(
            "return get_attribute('{}', '{}', 'frame')",
            game.scene_id(),
            checkpoint
        ))
    };
    assert_eq!(frame(&game), 0);
    assert!(game.world_texts().is_empty());

    // Touched, its flag turns green, and "Checkpoint!" shows over it, in the
    // world, for a moment
    game.teleport(1540.0, START.1);
    game.frames(3);
    assert_eq!(frame(&game), 1);
    assert_eq!(game.world_texts(), ["Checkpoint!"]);
    game.frames(75);
    assert!(game.world_texts().is_empty());

    // Fallen into a pit, the player comes back next to it
    game.teleport(1540.0, 700.0);
    game.frames(30);
    assert_eq!(game.state("lives"), 2.0);
    let (x, y) = game.player();
    assert!(
        close(x, 1540.0, 1.0) && close(y, START.1, 2.0),
        "at the checkpoint: ({}, {})",
        x,
        y
    );
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

/// The top of the ground at x around the hill from column 66 to 72: a
/// gentle rise, a 45° step, the top, and two 45° steps down.
fn hill_top(x: f32) -> f32 {
    let column = |c: f32| c * TILE;
    match x {
        x if (column(66.0)..column(68.0)).contains(&x) => 416.0 - (x - column(66.0)) / 2.0,
        x if (column(68.0)..column(69.0)).contains(&x) => 384.0 - (x - column(68.0)),
        x if (column(69.0)..column(71.0)).contains(&x) => 352.0,
        x if (column(71.0)..column(73.0)).contains(&x) => 352.0 + (x - column(71.0)),
        _ => 416.0,
    }
}

/// How far the player's feet are above the ground under them (below it if
/// negative), at (x, y).
fn above_hill(x: f32, y: f32) -> f32 {
    let ground = (0..=28)
        .map(|step| hill_top(x + step as f32))
        .fold(f32::MAX, f32::min);
    ground - (y + 42.0)
}

#[test]
fn test_the_hill_is_walked_up_and_down_its_slopes() {
    let mut game = Game::new();
    game.start_level();
    // Right of the spikes at columns 62 to 64, before the hill
    game.teleport(65.0 * TILE + 4.0, START.1);
    game.frames(20);
    let walk = |game: &mut Game, key: egui::Key, frames: usize| {
        let (mut floated, mut sank, mut slowest) = (0.0_f32, 0.0_f32, f32::MAX);
        game.frame(vec![Game::key(key, true)]);
        for _ in 0..frames {
            let before = game.player().0;
            game.frame(vec![]);
            let (x, y) = game.player();
            floated = floated.max(above_hill(x, y));
            sank = sank.max(-above_hill(x, y));
            slowest = slowest.min((x - before).abs());
        }
        game.frame(vec![Game::key(key, false)]);
        (floated, sank, slowest)
    };

    // Up the gentle rise and the 45° step, over the top, down the other
    // side: on its slopes all along, as fast as on the flat. (On the
    // ground, the player's feet are half a pixel above it, its skin as a
    // character; at a corner, they may be a little higher for a moment.)
    let (floated, sank, slowest) = walk(&mut game, egui::Key::ArrowRight, 72);
    let (x, _) = game.player();
    assert!(x > 73.0 * TILE, "over the hill: x = {}", x);
    assert!(
        floated < 5.0 && sank <= 0.5,
        "floated {} px, sank {} px",
        floated,
        sank
    );
    assert!(slowest > 3.0, "{} px in a frame", slowest);
    // ...and back
    let (floated, sank, slowest) = walk(&mut game, egui::Key::ArrowLeft, 72);
    let (x, _) = game.player();
    assert!(x < 66.0 * TILE, "back over the hill: x = {}", x);
    assert!(
        floated < 5.0 && sank <= 0.5,
        "floated {} px, sank {} px",
        floated,
        sank
    );
    assert!(slowest > 3.0, "{} px in a frame", slowest);

    // Standing on a 45° slope, it doesn't slide down
    game.teleport(72.0 * TILE + 6.0, 390.0 - 42.0);
    game.frames(10);
    let still = game.player();
    game.frames(60);
    let now = game.player();
    assert!(
        (now.0 - still.0).abs() < 0.5 && (now.1 - still.1).abs() < 0.5,
        "slid from {:?} to {:?}",
        still,
        now
    );
    let above = above_hill(now.0, now.1);
    assert!(
        (0.0..1.5).contains(&above),
        "on the slope: {:?}, {} px above",
        now,
        above
    );
    // ...and jumps off it
    game.frame(vec![Game::key(egui::Key::Space, true)]);
    game.frames(10);
    game.frame(vec![Game::key(egui::Key::Space, false)]);
    assert!(
        game.player().1 < now.1 - 40.0,
        "jumped: y = {}",
        game.player().1
    );
    game.frames(60);
    assert_eq!(game.state("lives"), 3.0);
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_reaching_the_flag_wins_and_keeps_the_best_time() {
    let mut game = Game::new();
    game.start_level();
    game.teleport(103.0 * TILE, START.1);
    game.hold(egui::Key::ArrowRight, 1.0);
    assert!(game.flag("won"), "won");
    assert!(game.texts().contains(&"You made it!".to_string()));
    let best: Option<f64> = game.lua("return load_data('best_time')");
    assert!(best.is_some_and(|time| time > 0.0), "{:?}", best);

    // Enter plays again, once the end screen has been up a moment (through
    // a half-second fade: the level starts over halfway)
    game.frames(40);
    game.tap(egui::Key::Enter);
    game.frames(5);
    assert!(game.flag("won"), "still fading out");
    assert!(game.runtime.transition_coverage() > 0.3);
    game.frames(15);
    assert!(!game.flag("won"));
    assert_eq!(game.state("lives"), 3.0);
    let (x, _) = game.player();
    assert!(close(x, START.0, 1.0), "from the start: x = {}", x);
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_losing_every_heart_ends_the_round() {
    let mut game = Game::new();
    game.start_level();
    game.lua::<()>("script_state.state.lives = 1");
    // Onto the spikes at column 40: the camera shakes
    game.teleport(40.0 * TILE + 2.0, START.1 - 40.0);
    let mut shake: f32 = 0.0;
    for _ in 0..30 {
        game.frames(1);
        let offset = (game.camera().1 - 270.0).abs();
        assert!(offset <= 7.0, "{}", offset);
        shake = shake.max(offset);
    }
    assert!(shake > 1.0, "{}", shake);
    assert!(game.flag("game_over"));
    assert!(game.texts().contains(&"Out of hearts".to_string()));
    // Once "Try again" has the focus, the right arrow moves it to "Title"
    game.frames(40);
    game.tap(egui::Key::ArrowRight);
    game.tap(egui::Key::Enter);
    game.frames(15);
    assert_eq!(game.scene_name(), "title");
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_gamepads_play_too() {
    let mut game = Game::new();
    let press = |button, pressed| {
        let event = if pressed {
            GamepadEvent::ButtonPressed { gamepad: 0, button }
        } else {
            GamepadEvent::ButtonReleased { gamepad: 0, button }
        };
        vec![GamepadEvent::Connected { gamepad: 0 }, event]
    };
    // A starts the game
    game.runtime
        .queue_gamepad_events(press(GamepadButton::South, true));
    game.frames(1);
    game.runtime
        .queue_gamepad_events(press(GamepadButton::South, false));
    game.frames(30);
    assert_eq!(game.scene_name(), "level");

    // The d-pad runs
    game.runtime
        .queue_gamepad_events(press(GamepadButton::DPadRight, true));
    game.frames(30);
    game.runtime
        .queue_gamepad_events(press(GamepadButton::DPadRight, false));
    game.frames(1);
    assert!(game.player().0 > START.0 + 80.0, "x = {}", game.player().0);

    // On a plank, the stick pushed diagonally runs on it; pushed down, it
    // drops through (the down action needs the stick pushed further)
    let stick = |x, y| {
        [(GamepadAxis::LeftStickX, x), (GamepadAxis::LeftStickY, y)]
            .map(|(axis, value)| GamepadEvent::AxisMoved {
                gamepad: 0,
                axis,
                value,
            })
            .to_vec()
    };
    game.teleport(23.0 * TILE, 10.0 * TILE - 43.0);
    game.frames(30);
    game.runtime.queue_gamepad_events(stick(-0.8, 0.6));
    game.frames(3);
    game.runtime.queue_gamepad_events(stick(0.0, 0.0));
    game.frames(30);
    let (_, on_plank) = game.player();
    assert!(
        close(on_plank, 10.0 * TILE - 42.5, 1.0),
        "still on a plank: y = {}",
        on_plank
    );
    game.runtime.queue_gamepad_events(stick(0.0, 1.0));
    game.frames(3);
    game.runtime.queue_gamepad_events(stick(0.0, 0.0));
    game.frames(60);
    assert!(
        game.player().1 > on_plank + 50.0,
        "dropped: y = {}",
        game.player().1
    );
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_the_music_crossfades_and_can_be_turned_off() {
    let (audio, mut output) = AudioEngine::offline(
        std::num::NonZero::new(22_050).unwrap(),
        std::num::NonZero::new(1).unwrap(),
    );
    let mut game = Game::with_audio(audio);
    let music = |game: &Game| game.runtime.audio().music().expect("music plays");
    let volume = |game: &Game, id| game.runtime.audio().volume(id);
    let title_music = music(&game);
    assert_eq!(volume(&game, title_music), Some(0.5));
    // Half a second of it, fading in (audio plays as it's read)
    let peak = output
        .by_ref()
        .take(11_025)
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    assert!(peak > 0.05, "{}", peak);

    // The level's music takes over
    game.start_level();
    let level_music = music(&game);
    assert_ne!(level_music, title_music);
    assert_eq!(volume(&game, level_music), Some(0.45));
    assert_eq!(volume(&game, title_music), Some(0.0), "fading out");

    // Quieter under the end screen; playing again, the same track plays on
    game.lua::<()>("script_state.state.lives = 1");
    game.teleport(40.0 * TILE + 2.0, START.1 - 40.0);
    game.frames(30);
    assert!(game.flag("game_over"));
    assert_eq!(volume(&game, level_music), Some(0.12));
    game.frames(40);
    game.tap(egui::Key::Enter);
    game.frames(20);
    assert!(!game.flag("game_over"));
    assert_eq!(music(&game), level_music);
    assert_eq!(volume(&game, level_music), Some(0.45));
    // M turns it off and on in the level too (the global script game.lua)
    game.tap(egui::Key::M);
    assert_eq!(game.runtime.audio().group_volume("music"), 0.0);
    game.tap(egui::Key::M);
    assert_eq!(game.runtime.audio().group_volume("music"), 1.0);

    // On the title screen, M turns the music off, for the next runs too
    game.tap(egui::Key::Escape);
    game.frames(20);
    assert_eq!(game.scene_name(), "title");
    assert_eq!(game.runtime.audio().group_volume("music"), 1.0);
    game.tap(egui::Key::M);
    assert_eq!(game.runtime.audio().group_volume("music"), 0.0);
    let off: bool = game.lua("return load_data('music_off')");
    assert!(off);
    game.tap(egui::Key::M);
    assert_eq!(game.runtime.audio().group_volume("music"), 1.0);
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_the_settings_are_kept_and_used() {
    let mut game = Game::new();
    let music_volume = |game: &Game| game.runtime.audio().group_volume("music");
    // Down to Settings, Enter opens them: the music's slider has the focus
    game.tap(egui::Key::ArrowDown);
    game.tap(egui::Key::Enter);
    assert!(game.labels().contains(&"Music volume".to_string()));
    for _ in 0..4 {
        game.tap(egui::Key::ArrowLeft);
    }
    assert!(
        close(music_volume(&game), 0.8, 0.001),
        "{}",
        music_volume(&game)
    );
    // The sounds' slider, the night's box, the hearts' list
    game.tap(egui::Key::ArrowDown);
    for _ in 0..10 {
        game.tap(egui::Key::ArrowLeft);
    }
    assert!(close(game.runtime.audio().group_volume("sfx"), 0.5, 0.001));
    game.tap(egui::Key::ArrowDown);
    game.tap(egui::Key::Enter);
    game.tap(egui::Key::ArrowDown);
    game.tap(egui::Key::Enter);
    assert!(
        game.labels().contains(&"5 hearts (easy)".to_string()),
        "open"
    );
    game.tap(egui::Key::ArrowUp);
    game.tap(egui::Key::Enter);
    // Esc closes the hearts' list only, then the settings
    game.tap(egui::Key::Enter);
    game.tap(egui::Key::Escape);
    let labels = game.labels();
    assert!(labels.contains(&"Music volume".to_string()), "{:?}", labels);
    assert!(
        !labels.contains(&"1 heart (hard)".to_string()),
        "{:?}",
        labels
    );
    game.tap(egui::Key::Escape);
    assert!(game.labels().contains(&"Play".to_string()));
    let kept: (f64, f64, bool, i64) = game.lua(
        "return load_data('music_volume'), load_data('sound_volume'), load_data('night'), load_data('hearts')",
    );
    assert!(close(kept.0 as f32, 0.8, 0.001) && close(kept.1 as f32, 0.5, 0.001));
    assert_eq!((kept.2, kept.3), (true, 5));

    // The round starts with 5 hearts, at night
    game.start_level();
    assert_eq!(game.state("lives"), 5.0);
    let camera = game.entity("main_camera");
    let ambient: String = game.lua(&format!(
        "return get_attribute('{}', '{}', 'ambient_light')",
        game.scene_id(),
        camera
    ));
    assert_eq!(ambient, "#262d52");
    assert!(game.float(camera, "post_bloom") > 0.0);
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_the_title_screen_quits_and_the_settings_fill_the_screen() {
    let mut game = Game::new();
    // In the settings, under the hearts' list: Fullscreen, kept for the
    // next runs (here, as in the editor, the window only says it is)
    game.tap(egui::Key::ArrowDown);
    game.tap(egui::Key::Enter);
    for _ in 0..4 {
        game.tap(egui::Key::ArrowDown);
    }
    game.tap(egui::Key::Enter);
    let (fullscreen, kept): (bool, bool) =
        game.lua("return is_fullscreen(), load_data('fullscreen')");
    assert!(fullscreen && kept);

    // On the title screen, Quit is under Settings: the game stops (an
    // exported game's window closes)
    game.tap(egui::Key::Escape);
    assert!(game.labels().contains(&"Quit".to_string()));
    game.tap(egui::Key::ArrowDown);
    game.tap(egui::Key::ArrowDown);
    game.tap(egui::Key::Enter);
    assert_eq!(game.runtime.get_state(), RuntimeState::Stopped);
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_the_platform_carries_the_player_over_the_pit() {
    let mut game = Game::new();
    game.start_level();
    let platform = game.entity("platform");
    // Its clip takes it from the pit's left edge to 96 px on and back
    let mut seen = (f32::MAX, f32::MIN);
    for _ in 0..240 {
        game.frames(1);
        let (x, y) = game.position(platform);
        assert_eq!(y, 13.0 * TILE);
        seen = (seen.0.min(x), seen.1.max(x));
    }
    assert!(
        close(seen.0, 51.0 * TILE, 1.0) && close(seen.1, 54.0 * TILE, 1.0),
        "{:?}",
        seen
    );

    // Dropped onto it, the player rides it without a key pressed
    let (x, _) = game.position(platform);
    game.teleport(x + 34.0, 13.0 * TILE - 60.0);
    game.frames(20);
    for _ in 0..4 {
        let (platform_from, _) = game.position(platform);
        let (from, _) = game.player();
        game.frames(30);
        let moved = game.position(platform).0 - platform_from;
        let rode = game.player().0 - from;
        assert!(
            close(rode, moved, 2.0),
            "rode {} as it moved {}",
            rode,
            moved
        );
        let (_, y) = game.player();
        assert!(close(y, 13.0 * TILE - 42.5, 1.0), "on it: y = {}", y);
    }
    assert_eq!(game.state("lives"), 3.0);
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

#[test]
fn test_lanterns_swing_when_brushed_and_settle() {
    let mut game = Game::new();
    game.start_level();
    let lantern = *game
        .runtime
        .get_scene_manager()
        .get_active_scene()
        .unwrap()
        .entities
        .values()
        .filter(|entity| entity.name == "lantern")
        .map(|entity| entity.id)
        .collect::<Vec<_>>()
        .iter()
        .min_by(|a, b| game.position(**a).0.total_cmp(&game.position(**b).0))
        .unwrap();
    let hanging = game.position(lantern);
    assert_eq!(game.float(lantern, "rotation"), 0.0);
    // Running under it sets it swinging
    game.frame(vec![Game::key(egui::Key::ArrowRight, true)]);
    let mut widest: f32 = 0.0;
    for _ in 0..90 {
        game.frames(1);
        widest = widest.max(game.float(lantern, "rotation").abs());
    }
    game.frame(vec![Game::key(egui::Key::ArrowRight, false)]);
    assert!(game.player().0 > hanging.0 + 40.0, "ran past it");
    assert!((5.0..60.0).contains(&widest), "swung {} degrees", widest);
    // Its hinge holds it to the post, and its motor (holding still, with
    // little force: like friction) slows it to a stop, near upright
    game.frames(300);
    let rotation = game.float(lantern, "rotation");
    game.frames(30);
    let still = game.float(lantern, "rotation");
    assert!(
        (still - rotation).abs() < 0.05 && still.abs() < 2.0,
        "still swinging: {} then {}",
        rotation,
        still
    );
    let now = game.position(lantern);
    assert!(
        close(now.0, hanging.0, 1.5) && close(now.1, hanging.1, 1.5),
        "{:?}",
        now
    );
    assert!(script_errors().is_empty(), "{:?}", script_errors());
}

/// The demo drawn offscreen with egui-wgpu, as a window shows it (the GPU
/// renderer's lights and post-processing included): the title screen and
/// places along the level, saved as PNG files to look at:
/// `SCREENSHOT_DIR=<dir> cargo test --test hilltop_hop_test screenshots --
/// --ignored`. Needs a GPU (a software one does).
#[test]
#[ignore = "draws screenshots on a GPU, run by hand"]
fn screenshots() {
    let Some(dir) = std::env::var_os("SCREENSHOT_DIR").map(PathBuf::from) else {
        eprintln!("Set SCREENSHOT_DIR to where the screenshots go");
        return;
    };
    let Some(offscreen) = Offscreen::new() else {
        eprintln!("No GPU adapter");
        return;
    };
    let mut game = Game::drawn(offscreen);
    game.frames(30);
    game.save(&dir, "hilltop_title");
    // The settings, then with the hearts' list open
    game.tap(egui::Key::ArrowDown);
    game.tap(egui::Key::Enter);
    game.frames(2);
    game.save(&dir, "hilltop_settings");
    for _ in 0..3 {
        game.tap(egui::Key::ArrowDown);
    }
    game.tap(egui::Key::Enter);
    game.frames(2);
    game.save(&dir, "hilltop_settings_list");
    game.tap(egui::Key::Escape);
    game.tap(egui::Key::Escape);
    game.tap(egui::Key::Enter);
    game.frames(60);
    assert_eq!(game.scene_name(), "level");
    game.save(&dir, "hilltop_level_start");
    // By day, then by night: the lamp posts, the moving platform, the goal
    for night in [false, true] {
        if night {
            game.lua::<()>("save_data('night', true)");
            game.tap(egui::Key::Escape);
            game.frames(40);
            game.tap(egui::Key::Enter);
            game.frames(60);
            assert_eq!(game.scene_name(), "level");
        }
        for x in [300.0, 1560.0, 3260.0] {
            game.teleport(x, 300.0);
            game.frames(90);
            let time = if night { "night" } else { "day" };
            game.save(&dir, &format!("hilltop_{}_{}", time, x));
        }
    }
}

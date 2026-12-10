//! Standalone game window used by exported games.
//!
//! The engine's player (`rust-2d-game-player`, see the `player/` package)
//! runs a game's project files without compiling anything: exported games
//! are that program, renamed after the game, with the project's data in a
//! `data` folder next to it ([`run_project`]). A program of its own can
//! run its game the same way, with its title:
//!
//! ```no_run
//! fn main() -> rust_2d_game_engine::eframe::Result<()> {
//!     rust_2d_game_engine::player::run("My Game")
//! }
//! ```
//!
//! The project files (`project.epm`, `scenes/`, `assets/`) are looked up in
//! the `data` folder next to the executable, then next to it, then in the
//! game's package folder when `cargo run` started it (so `cargo run -p
//! my_game` works from anywhere in a workspace), then in the working
//! directory.
//!
//! The window opens as the project's display settings say (`project.epm`;
//! see [`DisplaySettings`]): at the first scene's camera frame size unless
//! they give one. The scene's default camera is scaled to fit the window.
//! Scripts' `quit()` closes the window, and their `set_fullscreen` and
//! `set_window_size` change it. After a script calls `end_game()`, Enter or
//! R restarts the game. Save
//! data goes to the user's data folder, in a folder named after the game
//! (the `title`).

use crate::audio::AudioEngine;
use crate::input::{InputActions, InputHandler};
use crate::physics::PhysicsEngine;
use crate::project::{DisplaySettings, PROJECT_FILE_NAME, ProjectManager};
use crate::render::RenderEngine;
use crate::runtime::{CameraMode, GameRuntime, RuntimeState};
use crate::save::SaveData;
use crate::scene::SceneManager;
use eframe::egui;
use std::env;
use std::path::{Path, PathBuf};

/// Simulation rate of exported games, in steps per second.
const TARGET_FPS: u32 = 60;

/// The folder next to an exported game's executable that holds its
/// project files.
pub const DATA_FOLDER: &str = "data";

/// What a game is called when its project file doesn't say.
const UNTITLED: &str = "Game";

/// Open the game window and run the project in `project_dir`, or without
/// one, the project next to the executable (see the [module](self) docs):
/// what the engine's player does. The game's title, for its window and its
/// save data, is the project's name (`project.epm`).
pub fn run_project(project_dir: Option<PathBuf>) -> eframe::Result<()> {
    let project_dir = project_dir.unwrap_or_else(find_project_dir);
    let title = ProjectManager::load_project(&project_dir)
        .map(|metadata| metadata.project_name)
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| UNTITLED.to_string());
    run_in(project_dir, &title)
}

/// Open the game window and run the project found next to the executable
/// (see the [module](self) docs), titled `title`.
pub fn run(title: &str) -> eframe::Result<()> {
    run_in(find_project_dir(), title)
}

fn run_in(project_dir: PathBuf, title: &str) -> eframe::Result<()> {
    if let Err(e) = env::set_current_dir(&project_dir) {
        eprintln!("Can't enter {}: {}", project_dir.display(), e);
    }
    ProjectManager::set_project_path(project_dir.to_string_lossy().to_string());

    let mut runtime = GameRuntime::new(
        SceneManager::new(),
        PhysicsEngine::new(),
        RenderEngine::new(),
        InputHandler::new(),
        AudioEngine::new(),
        TARGET_FPS,
    );
    runtime.set_camera_mode(CameraMode::Game);
    runtime.set_gamepads(true);
    // Scripts' quit(), set_fullscreen and set_window_size apply to it
    runtime.set_owns_window(true);
    // Kept in the user's data folder, under the game's name
    runtime.set_save_data(SaveData::for_game(title));

    let mut display = DisplaySettings::default();
    let mut camera_size = None;
    let scenes = load_settings(&project_dir).and_then(|settings| {
        runtime.set_input_actions(settings.actions);
        runtime.set_global_scripts(settings.global_scripts);
        runtime.set_pixel_art(settings.display.pixel_art);
        display = settings.display;
        ProjectManager::load_scene_hierarchy(&project_dir)
            .map_err(|e| format!("Failed to load the game's scenes: {}", e))
    });
    let error = match scenes {
        Ok(scene_manager) => {
            camera_size = camera_frame_size(&scene_manager);
            runtime.set_scene_manager(scene_manager);
            runtime.run().err()
        }
        Err(e) => Some(e),
    };
    if let Some(error) = &error {
        eprintln!("{}", error);
    }

    let native_options = eframe::NativeOptions {
        viewport: window(&display, camera_size, &project_dir),
        ..Default::default()
    };
    eframe::run_native(
        title,
        native_options,
        Box::new(move |creation| {
            let mut runtime = runtime;
            runtime.set_gpu(crate::render::GpuTarget::of(creation));
            Ok(Box::new(PlayerApp { runtime, error }))
        }),
    )
}

/// The directory holding the game's `scenes/` folder: the `data` folder
/// next to the executable, next to it, the package `cargo run` started, or
/// the working directory; else the executable's directory (which then
/// fails to load with a clear error).
fn find_project_dir() -> PathBuf {
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    // Set by `cargo run` for the program it runs
    let package_dir = env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    find_project_dir_in(exe_dir, package_dir, env::current_dir().ok())
}

/// The first of these folders that holds a project's scenes, the
/// executable's `data` folder first; the executable's folder if none does.
fn find_project_dir_in(
    exe_dir: Option<PathBuf>,
    package_dir: Option<PathBuf>,
    current_dir: Option<PathBuf>,
) -> PathBuf {
    let data_dir = exe_dir.as_ref().map(|dir| dir.join(DATA_FOLDER));
    [data_dir, exe_dir.clone(), package_dir, current_dir]
        .into_iter()
        .flatten()
        .find(|dir| dir.join("scenes").join("scene_manager.json").is_file())
        .or(exe_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// How a game plays, as its `project.epm` says.
#[derive(Debug)]
struct GameSettings {
    actions: InputActions,
    display: DisplaySettings,
    /// Its global scripts' files
    global_scripts: Vec<PathBuf>,
}

/// The game's input actions, display settings and global scripts, from the
/// `project.epm` next to its scenes; none and the defaults without one
/// (games built before builds included it).
fn load_settings(project_dir: &Path) -> Result<GameSettings, String> {
    if !project_dir.join(PROJECT_FILE_NAME).is_file() {
        return Ok(GameSettings {
            actions: InputActions::new(),
            display: DisplaySettings::default(),
            global_scripts: Vec::new(),
        });
    }
    ProjectManager::load_project(project_dir)
        .map(|metadata| GameSettings {
            global_scripts: metadata.global_script_paths(),
            actions: metadata.input_actions,
            display: metadata.display,
        })
        .map_err(|e| format!("Failed to load the game's settings: {}", e))
}

/// Largest side of a window icon: a bigger image is scaled down.
const MAX_ICON_SIDE: u32 = 256;

/// How the game's window opens: as `display` says, at the camera frame's
/// size (`camera_size`) unless it gives a size, else 800 x 600. What can't
/// be (a size out of range, an icon that doesn't load) is reported and
/// left out.
fn window(
    display: &DisplaySettings,
    camera_size: Option<[f32; 2]>,
    project_dir: &Path,
) -> egui::ViewportBuilder {
    let size = display
        .window_size
        .filter(|size| match DisplaySettings::check_window_size(*size) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("Ignoring the window size: {}", e);
                false
            }
        })
        .map(|(width, height)| [width as f32, height as f32])
        .or(camera_size)
        .unwrap_or([800.0, 600.0]);
    let mut window = egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_resizable(display.resizable);
    if display.fullscreen {
        window = window.with_fullscreen(true);
    }
    if let Some(icon) = &display.icon {
        let path = icon
            .split('/')
            .filter(|part| !part.is_empty())
            .fold(project_dir.to_path_buf(), |path, part| path.join(part));
        match image::open(&path) {
            Ok(image) => {
                let image = if image.width().max(image.height()) > MAX_ICON_SIDE {
                    image.thumbnail(MAX_ICON_SIDE, MAX_ICON_SIDE)
                } else {
                    image
                };
                let rgba = image.to_rgba8();
                window = window.with_icon(egui::IconData {
                    width: rgba.width(),
                    height: rgba.height(),
                    rgba: rgba.into_raw(),
                });
            }
            Err(e) => eprintln!("Can't load the window icon {}: {}", path.display(), e),
        }
    }
    window
}

/// Size of the active scene's camera frame, used as the initial window size.
fn camera_frame_size(scene_manager: &SceneManager) -> Option<[f32; 2]> {
    let scene = scene_manager.get_active_scene()?;
    let camera = scene.get_entity(scene.default_camera?).ok()?;
    let zoom = camera.get_camera_zoom();
    let size = [
        camera.get_camera_width() / zoom,
        camera.get_camera_height() / zoom,
    ];
    (size[0] >= 1.0 && size[1] >= 1.0 && size.iter().all(|v| v.is_finite())).then_some(size)
}

struct PlayerApp {
    runtime: GameRuntime,
    /// Shown instead of the game when it couldn't start
    error: Option<String>,
}

impl eframe::App for PlayerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();

        if let Some(error) = &self.error {
            ui.painter()
                .rect_filled(rect, 0.0, egui::Color32::from_gray(20));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                error,
                egui::FontId::proportional(16.0),
                egui::Color32::LIGHT_RED,
            );
            return;
        }

        self.runtime.update(&ctx, ui, rect);

        if self.runtime.get_state() == RuntimeState::Ended {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Game over - press Enter to play again",
                egui::FontId::proportional(24.0),
                egui::Color32::WHITE,
            );
            let restart =
                ctx.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::R));
            if restart {
                self.error = self.runtime.restart().err();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DisplaySettings, find_project_dir_in, load_settings, window};

    #[test]
    fn test_projects_are_found_where_cargo_run_started_them() {
        let guard = tempfile::Builder::new()
            .prefix("rust2d_player_")
            .tempdir()
            .unwrap();
        let root = guard.path();
        let (exe, game, elsewhere) = (root.join("target"), root.join("game"), root.join("cwd"));
        for dir in [&exe, &elsewhere, &game.join("scenes")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(game.join("scenes").join("scene_manager.json"), "{}").unwrap();

        // `cargo run -p game` from the workspace root: only the package
        // folder has the project
        let found = find_project_dir_in(
            Some(exe.clone()),
            Some(game.clone()),
            Some(elsewhere.clone()),
        );
        assert_eq!(found, game);
        // A game whose project files are next to its executable
        let found = find_project_dir_in(Some(game.clone()), None, Some(elsewhere.clone()));
        assert_eq!(found, game);
        // An exported game, started from anywhere: in the data folder next
        // to the executable, before anything else
        let player = root.join("exported");
        let data = player.join(super::DATA_FOLDER);
        std::fs::create_dir_all(data.join("scenes")).unwrap();
        std::fs::write(data.join("scenes").join("scene_manager.json"), "{}").unwrap();
        let found = find_project_dir_in(Some(player), Some(game.clone()), None);
        assert_eq!(found, data);
        // Nowhere: the executable's folder
        assert_eq!(
            find_project_dir_in(Some(exe.clone()), None, Some(elsewhere)),
            exe
        );
    }

    #[test]
    fn test_input_actions_come_from_the_project_file() {
        let guard = tempfile::Builder::new()
            .prefix("rust2d_player_")
            .tempdir()
            .unwrap();
        let game = guard.path();
        // Built before builds included project.epm: no actions
        let settings = load_settings(game).unwrap();
        assert!(settings.actions.is_empty() && settings.display.is_default());
        assert!(settings.global_scripts.is_empty());

        let file = game.join("project.epm");
        std::fs::write(
            &file,
            r#"{"project_name": "game", "input_actions": {"jump": ["key:Space", "pad:a"]},
                "global_scripts": ["assets/scripts/game.lua"]}"#,
        )
        .unwrap();
        let settings = load_settings(game).unwrap();
        assert_eq!(settings.actions.bindings("jump").map(<[_]>::len), Some(2));
        assert_eq!(
            settings.global_scripts,
            vec![game.join("assets").join("scripts").join("game.lua")]
        );

        std::fs::write(
            &file,
            r#"{"project_name": "game", "input_actions": {"jump": ["key:Spcae"]}}"#,
        )
        .unwrap();
        let error = load_settings(game).unwrap_err();
        assert!(error.contains("key:Spcae"), "{}", error);
    }

    #[test]
    fn test_the_window_opens_as_the_display_settings_say() {
        let guard = tempfile::Builder::new()
            .prefix("rust2d_player_")
            .tempdir()
            .unwrap();
        let game = guard.path();
        std::fs::create_dir_all(game.join("assets").join("images")).unwrap();
        image::RgbaImage::new(512, 256)
            .save(game.join("assets").join("images").join("icon.png"))
            .unwrap();
        std::fs::write(
            game.join("project.epm"),
            r#"{"project_name": "game", "display": {"window_size": [960, 540],
                "fullscreen": true, "resizable": false,
                "icon": "assets/images/icon.png", "pixel_art": true}}"#,
        )
        .unwrap();
        let display = load_settings(game).unwrap().display;
        assert!(display.pixel_art);
        let opened = window(&display, Some([400.0, 300.0]), game);
        assert_eq!(opened.inner_size, Some(egui::vec2(960.0, 540.0)));
        assert_eq!(
            (opened.fullscreen, opened.resizable),
            (Some(true), Some(false))
        );
        let icon = opened.icon.expect("the icon");
        assert_eq!((icon.width, icon.height), (256, 128), "scaled down");

        // By default: the camera frame's size, resizable, no icon; a size
        // that can't be, or an icon that isn't there, is left out
        let opened = window(&DisplaySettings::default(), Some([400.0, 300.0]), game);
        assert_eq!(opened.inner_size, Some(egui::vec2(400.0, 300.0)));
        assert_eq!((opened.fullscreen, opened.resizable), (None, Some(true)));
        assert!(opened.icon.is_none());
        let odd = DisplaySettings {
            window_size: Some((10, 100_000)),
            icon: Some("assets/images/missing.png".to_string()),
            ..DisplaySettings::default()
        };
        let opened = window(&odd, None, game);
        assert_eq!(opened.inner_size, Some(egui::vec2(800.0, 600.0)));
        assert!(opened.icon.is_none());
    }
}

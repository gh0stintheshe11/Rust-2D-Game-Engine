//! Exporting a game: the engine's player (`rust-2d-game-player`), renamed
//! after the game, with the project's data in a `data` folder next to it.
//! Nothing is compiled: a game is its project files, and the player runs
//! them (see `rust_2d_game_engine::player`).

use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use strip_ansi_escapes::strip;

use rust_2d_game_engine::logger::LOGGER;
use rust_2d_game_engine::player::DATA_FOLDER;
use rust_2d_game_engine::project::PROJECT_FILE_NAME;

/// The engine's license and attribution notice. Apache-2.0 requires both to
/// accompany every distribution of the engine, including games made with
/// it, so exports put them next to the game.
const ENGINE_LICENSE: &str = include_str!("../../../LICENSE");
const ENGINE_NOTICE: &str = include_str!("../../../NOTICE");

/// The player's name, as cargo builds it.
const PLAYER: &str = "rust-2d-game-player";

/// The folders of a project the game reads while it runs, besides its
/// project file.
const GAME_FOLDERS: [&str; 2] = ["assets", "scenes"];

/// A platform games are exported for, with a player of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Windows,
    MacOs,
}

impl Platform {
    pub const ALL: [Platform; 3] = [Platform::Linux, Platform::Windows, Platform::MacOs];

    /// Its name in the engine's release files: `linux-x86_64`, ...
    pub fn name(self) -> &'static str {
        match self {
            Platform::Linux => "linux-x86_64",
            Platform::Windows => "windows-x86_64",
            Platform::MacOs => "macos-aarch64",
        }
    }

    /// Its name for people.
    pub fn label(self) -> &'static str {
        match self {
            Platform::Linux => "Linux",
            Platform::Windows => "Windows",
            Platform::MacOs => "macOS",
        }
    }

    /// The platform this editor runs on, if games are exported for it.
    pub fn current() -> Option<Platform> {
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Some(Platform::Linux)
        } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            Some(Platform::Windows)
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            Some(Platform::MacOs)
        } else {
            None
        }
    }

    fn executable_suffix(self) -> &'static str {
        match self {
            Platform::Windows => ".exe",
            _ => "",
        }
    }

    /// The player's file name in the engine's releases:
    /// `rust-2d-game-player-windows-x86_64.exe`, ...
    pub fn player_file(self) -> String {
        format!("{}-{}{}", PLAYER, self.name(), self.executable_suffix())
    }
}

/// Where the player for `platform` is: next to the editor under its
/// release name (`rust-2d-game-player-<platform>`), else, for this
/// computer's platform, as cargo names it (`rust-2d-game-player`), next to
/// the editor or in the engine checkout the editor was built from.
pub fn find_player(platform: Platform) -> Option<PathBuf> {
    let editor_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    find_player_in(
        platform,
        editor_dir.as_deref(),
        engine_checkout().as_deref(),
    )
}

fn find_player_in(
    platform: Platform,
    editor_dir: Option<&Path>,
    checkout: Option<&Path>,
) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = editor_dir
        .map(|dir| dir.join(platform.player_file()))
        .into_iter()
        .collect();
    if Some(platform) == Platform::current() {
        let built = format!("{}{}", PLAYER, platform.executable_suffix());
        candidates.extend(editor_dir.map(|dir| dir.join(&built)));
        if let Some(checkout) = checkout {
            for profile in ["release", "debug"] {
                candidates.push(checkout.join("target").join(profile).join(&built));
            }
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

/// The engine checkout this editor was built from, if it's on this
/// computer (it isn't for the editor of a release).
pub fn engine_checkout() -> Option<PathBuf> {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?;
    engine
        .join("src")
        .join("lib.rs")
        .is_file()
        .then(|| engine.to_path_buf())
}

/// Build the player for this computer with cargo, in the engine checkout
/// the editor was built from (an editor run from a checkout, with no
/// player next to it): its output goes to the console's Debug tab. Returns
/// where the player is. It reads gamepads when the editor does (on Linux,
/// both are built with the `gamepads` feature).
pub fn build_player() -> Result<PathBuf, String> {
    let checkout = engine_checkout()
        .ok_or("No player was found next to the editor, nor an engine checkout")?;
    let platform = Platform::current().ok_or("Games can't be exported on this computer")?;
    LOGGER.info("Building the player (once): see the console's Debug tab");
    let manifest = checkout.join("Cargo.toml").to_string_lossy().into_owned();
    let mut args = vec![
        "build",
        "--release",
        "--color=always",
        "-p",
        PLAYER,
        "--manifest-path",
        &manifest,
    ];
    if cfg!(feature = "gamepads") {
        args.extend(["--features", "gamepads"]);
    }
    let mut child = spawn_cargo(&args, &checkout)?;
    let stdout = child.stdout.take().map(|out| forward_lines(out, false));
    let stderr = child.stderr.take().map(|err| forward_lines(err, true));
    let status = child
        .wait()
        .map_err(|e| format!("Failed to wait on cargo: {}", e))?;
    for reader in [stdout, stderr].into_iter().flatten() {
        // A reader thread that panicked only loses log lines
        let _ = reader.join();
    }
    if !status.success() {
        return Err("Building the player failed".into());
    }
    let player = checkout.join("target").join("release").join(format!(
        "{}{}",
        PLAYER,
        platform.executable_suffix()
    ));
    player
        .is_file()
        .then_some(player)
        .ok_or_else(|| "cargo built no player".to_string())
}

/// The folder an exported game goes in, under the project:
/// `export/<platform>/<game>`.
pub fn export_folder(project_path: &Path, platform: Platform, title: &str) -> PathBuf {
    project_path
        .join("export")
        .join(platform.name())
        .join(file_name(title))
}

/// Export the project for `platform` into `folder` (see [`export_folder`]):
/// `player` copied as the game's executable, named after `title`, the
/// project's data (`project.epm`, `scenes/`, `assets/`) in `data/`, and the
/// engine's license files in `licenses/`. A game exported there before is
/// replaced; a folder holding anything else is left alone.
pub fn export_game(
    project_path: &Path,
    title: &str,
    player: &Path,
    platform: Platform,
    folder: &Path,
) -> Result<(), String> {
    if folder.exists() {
        // Only what an export made: a folder with a data folder, or empty
        let ours = folder.join(DATA_FOLDER).is_dir()
            || fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_none());
        if !ours {
            return Err(format!(
                "{} holds something else than an exported game: move it away first",
                folder.display()
            ));
        }
        fs::remove_dir_all(folder)
            .map_err(|e| format!("Can't replace the game exported before: {}", e))?;
    }
    let data = folder.join(DATA_FOLDER);
    fs::create_dir_all(&data).map_err(|e| format!("Can't create {}: {}", data.display(), e))?;
    let executable = folder.join(format!(
        "{}{}",
        file_name(title),
        platform.executable_suffix()
    ));
    fs::copy(player, &executable).map_err(|e| format!("Can't copy the player: {}", e))?;
    copy_project_files(project_path, &data)?;
    write_engine_licenses(folder)
        .map_err(|e| format!("Failed to write the engine's license files: {}", e))
}

/// A game's title as a file name: characters file systems refuse replaced,
/// without dots or spaces at its end ("Game" when nothing's left).
fn file_name(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_end_matches(['.', ' ']).to_string();
    if name.is_empty() {
        "Game".to_string()
    } else {
        name
    }
}

/// Copy what the game reads while it runs into `data`: the `assets` and
/// `scenes` folders, and `project.epm`.
fn copy_project_files(project_path: &Path, data: &Path) -> Result<(), String> {
    for folder in GAME_FOLDERS {
        let source = project_path.join(folder);
        if source.exists() {
            copy_directory_contents(&source, &data.join(folder))
                .map_err(|e| format!("Failed to copy {}: {}", folder, e))?;
        }
    }
    fs::copy(
        project_path.join(PROJECT_FILE_NAME),
        data.join(PROJECT_FILE_NAME),
    )
    .map(|_| ())
    .map_err(|e| format!("Failed to copy {}: {}", PROJECT_FILE_NAME, e))
}

/// Put the engine's LICENSE and NOTICE in `<dir>/licenses/rust-2d-game-engine/`.
fn write_engine_licenses(dir: &Path) -> io::Result<()> {
    let licenses = dir.join("licenses").join("rust-2d-game-engine");
    fs::create_dir_all(&licenses)?;
    fs::write(licenses.join("LICENSE"), ENGINE_LICENSE)?;
    fs::write(licenses.join("NOTICE"), ENGINE_NOTICE)
}

/// Start `cargo` with `args` in `dir`, with piped output. Editors launched
/// from a desktop environment (e.g. Finder on macOS) often don't have
/// `~/.cargo/bin` on their PATH, so that location is tried too.
fn spawn_cargo(args: &[&str], dir: &Path) -> Result<Child, String> {
    let spawn = |program: &Path| {
        Command::new(program)
            .args(args)
            .current_dir(dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    };
    match spawn(Path::new("cargo")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let fallback = cargo_home().map(|home| home.join("bin").join("cargo"));
            match fallback {
                Some(cargo) => spawn(&cargo).map_err(|e| {
                    format!(
                        "Can't run cargo (not on PATH, and {}: {})",
                        cargo.display(),
                        e
                    )
                }),
                None => Err(format!("Can't run cargo: {}", e)),
            }
        }
        other => other.map_err(|e| format!("Can't run cargo: {}", e)),
    }
}

fn cargo_home() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|home| PathBuf::from(home).join(".cargo"))
        })
}

/// Echo a child process's output to the terminal (in color) and to the
/// editor console (plain text), line by line. Lines that aren't valid UTF-8
/// are converted lossily instead of ending the stream.
fn forward_lines(
    stream: impl Read + Send + 'static,
    is_stderr: bool,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches('\r');
            if is_stderr {
                eprintln!("{}", line);
            } else {
                println!("{}", line);
            }
            LOGGER.debug(String::from_utf8_lossy(&strip(line.as_bytes())));
        }
    })
}

/// Recursively copy directory contents, preserving the structure.
fn copy_directory_contents(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let dst_path = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_directory_contents(&entry.path(), &dst_path)?;
        } else {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, contents: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    #[test]
    fn test_games_are_the_player_and_the_projects_data() {
        let guard = tempfile::Builder::new()
            .prefix("rust2d_export_")
            .tempdir()
            .unwrap();
        let (project, player) = (guard.path().join("game"), guard.path().join("player"));
        for (file, contents) in [
            ("project.epm", r#"{"project_name": "game"}"#),
            ("scenes/scene_manager.json", "{}"),
            ("assets/images/hero.png", "png"),
            ("src/main.rs", "fn main() {}"),
            ("saves/save.json", "{}"),
        ] {
            write(&project.join(file), contents);
        }
        write(&player, "the player");

        let folder = export_folder(&project, Platform::Windows, "Star: Catcher?");
        assert_eq!(folder, project.join("export/windows-x86_64/Star_ Catcher_"));
        export_game(
            &project,
            "Star: Catcher?",
            &player,
            Platform::Windows,
            &folder,
        )
        .unwrap();
        let executable = folder.join("Star_ Catcher_.exe");
        assert_eq!(fs::read_to_string(&executable).unwrap(), "the player");
        for file in [
            "project.epm",
            "scenes/scene_manager.json",
            "assets/images/hero.png",
        ] {
            assert!(folder.join(DATA_FOLDER).join(file).is_file(), "{}", file);
        }
        assert!(
            !folder.join(DATA_FOLDER).join("src").exists(),
            "sources stay behind"
        );
        assert!(
            !folder.join(DATA_FOLDER).join("saves").exists(),
            "saves too"
        );
        let notice =
            fs::read_to_string(folder.join("licenses/rust-2d-game-engine/NOTICE")).unwrap();
        assert!(notice.contains("Rust 2D Game Engine"));

        // Exported again, it's replaced: what was taken from the project
        // goes
        fs::remove_file(project.join("assets/images/hero.png")).unwrap();
        export_game(
            &project,
            "Star: Catcher?",
            &player,
            Platform::Windows,
            &folder,
        )
        .unwrap();
        assert!(
            !folder
                .join(DATA_FOLDER)
                .join("assets/images/hero.png")
                .exists()
        );
        // A folder of something else isn't
        let elsewhere = guard.path().join("notes");
        write(&elsewhere.join("todo.txt"), "keep");
        assert!(export_game(&project, "x", &player, Platform::Linux, &elsewhere).is_err());
        assert!(elsewhere.join("todo.txt").is_file());
    }

    #[test]
    fn test_players_are_found_next_to_the_editor_or_in_the_checkout() {
        let guard = tempfile::Builder::new()
            .prefix("rust2d_players_")
            .tempdir()
            .unwrap();
        let (editor, checkout) = (guard.path().join("editor"), guard.path().join("engine"));
        fs::create_dir_all(&editor).unwrap();
        assert_eq!(find_player_in(Platform::Linux, Some(&editor), None), None);
        // Players of the releases, for any platform
        for platform in Platform::ALL {
            write(&editor.join(platform.player_file()), "player");
            assert_eq!(
                find_player_in(platform, Some(&editor), None),
                Some(editor.join(platform.player_file()))
            );
        }
        // This computer's, as cargo builds it, next to the editor or in the
        // checkout
        let Some(here) = Platform::current() else {
            return;
        };
        fs::remove_file(editor.join(here.player_file())).unwrap();
        let built = format!("{}{}", PLAYER, here.executable_suffix());
        write(&checkout.join("target/debug").join(&built), "player");
        assert_eq!(
            find_player_in(here, Some(&editor), Some(&checkout)),
            Some(checkout.join("target/debug").join(&built))
        );
        write(&editor.join(&built), "player");
        assert_eq!(
            find_player_in(here, Some(&editor), Some(&checkout)),
            Some(editor.join(&built))
        );
        assert_eq!(
            Platform::Windows.player_file(),
            "rust-2d-game-player-windows-x86_64.exe"
        );
    }
}

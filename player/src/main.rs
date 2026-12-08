//! The engine's player. An exported game is this program, renamed after
//! the game, with the game's project files in a `data` folder next to it:
//! the editor exports games by copying it, without compiling anything (see
//! docs/project.md). Started with a folder, it runs the game in that folder.

// No console window behind the game on Windows: problems show in the window
#![windows_subsystem = "windows"]

fn main() -> rust_2d_game_engine::eframe::Result<()> {
    let folder = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    rust_2d_game_engine::player::run_project(folder)
}

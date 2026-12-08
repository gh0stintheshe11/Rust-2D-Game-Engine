//! Editor-side project operations: scaffolding new projects, importing assets
//! and exporting games. Reading and writing project files lives in the
//! engine (`rust_2d_game_engine::project`).

pub(crate) mod export;
mod import;
mod scaffold;

pub use export::{Platform, build_player, export_folder, export_game, find_player};
pub use import::{AssetType, import_asset};
pub use scaffold::create_project;

//! Editor-side project operations: scaffolding new projects, importing assets
//! and exporting games. Reading and writing project files lives in the
//! engine (`rust_2d_game_engine::project`).

pub(crate) mod export;
mod import;
mod scaffold;

pub use export::{Platform, build_player, export_folder, export_game, find_player};
pub use import::{AssetType, import_asset};
pub use scaffold::create_project;

use std::path::Path;

/// A path under the project, relative to it with `/` separators, as
/// project files store paths; `None` for a path outside it.
pub fn relative(path: &Path, project_path: &Path) -> Option<String> {
    let relative = path.strip_prefix(project_path).ok()?;
    let parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(parts.join("/"))
}

/// How the editor shows a file: relative to the project when it's in it.
pub fn display_path(path: &Path, project_path: &Path) -> String {
    relative(path, project_path).unwrap_or_else(|| path.to_string_lossy().into_owned())
}

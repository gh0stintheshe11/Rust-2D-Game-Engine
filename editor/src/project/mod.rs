//! Editor-side project operations: scaffolding new projects, importing assets
//! and exporting games. Reading and writing project files lives in the
//! engine (`rust_2d_game_engine::project`).

pub(crate) mod export;
mod import;
mod new_file;
mod scaffold;

pub use export::{Platform, build_player, export_folder, export_game, find_player};
pub use import::{AssetType, import_asset};
pub use new_file::{NewFileKind, create_new};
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

/// Give an entity the atlas in a file of the project: its `atlas`
/// attribute names the file, and the atlas's image becomes the entity's
/// first image (in place of the one it had), which its frames are cut
/// from.
pub fn use_atlas(
    entity: &mut rust_2d_game_engine::scene::Entity,
    atlas: &Path,
    project_path: &Path,
) -> Result<(), String> {
    let loaded = rust_2d_game_engine::render::Atlas::load(atlas)?;
    let name =
        relative(atlas, project_path).ok_or_else(|| "it isn't in the project".to_string())?;
    entity.set_or_create_attribute(
        rust_2d_game_engine::render::ATLAS_ATTRIBUTE,
        rust_2d_game_engine::scene::AttributeValue::String(name),
    )?;
    entity.images.retain(|image| *image != loaded.image);
    match entity.images.first_mut() {
        Some(first) => *first = loaded.image,
        None => entity.images.push(loaded.image),
    }
    Ok(())
}

/// How the editor shows a file: relative to the project when it's in it.
pub fn display_path(path: &Path, project_path: &Path) -> String {
    relative(path, project_path).unwrap_or_else(|| path.to_string_lossy().into_owned())
}

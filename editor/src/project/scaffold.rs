use std::fs;
use std::path::Path;

use rust_2d_game_engine::input::InputActions;
use rust_2d_game_engine::project::{LoadedProject, ProjectManager, ProjectMetadata};
use rust_2d_game_engine::scene::SceneManager;

/// Folders every new project starts with.
const PROJECT_FOLDERS: &[&str] = &["assets/images", "assets/sounds", "assets/scripts", "scenes"];

/// Create a new game project at `project_path`: folder layout, metadata and
/// a starter scene. A game is its project files, which the engine's player
/// runs (see `export`): nothing to compile. The folder must not exist yet,
/// or be empty. On success the project becomes the current project.
pub fn create_project(project_path: &Path) -> Result<LoadedProject, String> {
    let project_name = project_path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty())
        .ok_or("The project folder needs a name")?;
    let occupied = fs::read_dir(project_path).is_ok_and(|mut entries| entries.next().is_some());
    if occupied {
        return Err(format!(
            "{} already exists and isn't empty",
            project_path.display()
        ));
    }

    for folder in PROJECT_FOLDERS {
        let path = project_path.join(folder);
        fs::create_dir_all(&path)
            .map_err(|e| format!("Failed to create folder {}: {}", path.display(), e))?;
    }

    let metadata = ProjectMetadata {
        project_name: project_name.to_string(),
        version: "1.0.0".to_string(),
        display: Default::default(),
        input_actions: InputActions::defaults(),
        global_scripts: Vec::new(),
        project_path: project_path.to_string_lossy().into_owned(),
    };
    ProjectManager::save_project(project_path, &metadata)?;
    // saves/: what games played in the editor save; export/: exported games
    fs::write(project_path.join(".gitignore"), "/saves\n/export\n")
        .map_err(|e| format!("Failed to create .gitignore: {}", e))?;

    // A starter scene, so a new project is immediately playable/buildable
    let mut scene_manager = SceneManager::new();
    let scene_id = scene_manager
        .create_scene("main")
        .map_err(|e| format!("Failed to create default scene: {}", e))?;
    scene_manager
        .set_active_scene(scene_id)
        .map_err(|e| format!("Failed to activate default scene: {}", e))?;
    ProjectManager::save_scene_hierarchy(project_path, &scene_manager)?;

    ProjectManager::set_project_path(metadata.project_path.clone());
    Ok(LoadedProject {
        metadata,
        scene_manager,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A path named `name` in a temp folder removed when the returned guard
    /// is dropped.
    fn temp_dir(name: &str) -> (tempfile::TempDir, PathBuf) {
        let guard = tempfile::Builder::new()
            .prefix("rust2d_scaffold_")
            .tempdir()
            .unwrap();
        let path = guard.path().join(name);
        (guard, path)
    }

    #[test]
    fn test_created_project_is_playable_and_exportable() {
        let (_guard, project) = temp_dir("My Cool Game!");
        let loaded = create_project(&project).expect("create_project");

        // Data only: nothing to compile
        assert!(!project.join("Cargo.toml").exists() && !project.join("src").exists());
        assert_eq!(loaded.metadata.project_name, "My Cool Game!");
        let ignored = fs::read_to_string(project.join(".gitignore")).unwrap();
        assert!(ignored.contains("/export") && ignored.contains("/saves"));
        // Input actions to start from, in the project file the game reads
        assert_eq!(loaded.metadata.input_actions, InputActions::defaults());
        let reloaded = ProjectManager::load_project(&project).unwrap();
        assert_eq!(reloaded.input_actions, InputActions::defaults());

        // A starter scene exists and is active, so Play works immediately
        assert_eq!(loaded.scene_manager.scenes.len(), 1);
        assert!(loaded.scene_manager.active_scene.is_some());

        let reloaded = ProjectManager::load_project_full(&project).expect("reload");
        assert_eq!(reloaded.scene_manager.scenes.len(), 1);
    }

    #[test]
    fn test_existing_folders_are_not_overwritten() {
        let (_guard, project) = temp_dir("taken");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("notes.txt"), "keep me").unwrap();

        assert!(create_project(&project).is_err());
        assert!(!project.join("project.epm").exists());
        assert_eq!(
            fs::read_to_string(project.join("notes.txt")).unwrap(),
            "keep me"
        );
    }
}

//! New files made from the editor (the files panel): a script, a data file
//! or a folder, in a folder of the project, from a template.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// What the files panel makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewFileKind {
    /// A Lua script, from a template with `init` and `update`
    Script,
    /// A JSON file for `load_json`, an empty object
    DataFile,
    Folder,
}

impl NewFileKind {
    pub const ALL: [NewFileKind; 3] = [
        NewFileKind::Script,
        NewFileKind::DataFile,
        NewFileKind::Folder,
    ];

    /// Its menu item.
    pub fn label(self) -> &'static str {
        match self {
            NewFileKind::Script => "New Script…",
            NewFileKind::DataFile => "New Data File…",
            NewFileKind::Folder => "New Folder…",
        }
    }

    /// What it's called in messages.
    pub fn noun(self) -> &'static str {
        match self {
            NewFileKind::Script => "script",
            NewFileKind::DataFile => "data file",
            NewFileKind::Folder => "folder",
        }
    }

    /// The extension a name gets unless it has it: none for a folder.
    pub fn extension(self) -> Option<&'static str> {
        match self {
            NewFileKind::Script => Some("lua"),
            NewFileKind::DataFile => Some("json"),
            NewFileKind::Folder => None,
        }
    }

    /// Where it goes unless a folder is chosen: scripts with the scripts
    /// (`require` and the inspector look there), data files in
    /// `assets/data`, folders in `assets`.
    pub fn default_folder(self, project_path: &Path) -> PathBuf {
        let assets = project_path.join("assets");
        match self {
            NewFileKind::Script => assets.join("scripts"),
            NewFileKind::DataFile => assets.join("data"),
            NewFileKind::Folder => assets,
        }
    }

    /// What a new file holds, `name` being its file's name without the
    /// extension.
    fn template(self, name: &str) -> String {
        match self {
            NewFileKind::Script => format!(
                "-- {name}: runs for each entity it's on (drop the file on an entity, or\n\
                 -- Attach Asset in the entity's menu in the hierarchy), with a `self` of\n\
                 -- its own.\n\
                 \n\
                 function init(scene_id, entity_id)\n\
                 end\n\
                 \n\
                 function update(scene_id, entity_id)\n\
                 end\n"
            ),
            NewFileKind::DataFile => "{\n}\n".to_string(),
            NewFileKind::Folder => String::new(),
        }
    }
}

/// What's wrong with a name for a new file or folder, if anything: it's
/// a single name, which every system takes.
fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Give it a name".to_string());
    }
    if name == "." || name == ".." {
        return Err(format!("'{}' can't be a name", name));
    }
    if let Some(bad) = name.chars().find(|c| {
        c.is_control() || matches!(c, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
    }) {
        return Err(format!(
            "A name can't have '{}' in it",
            bad.escape_default()
        ));
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("A name can't end with a dot or a space".to_string());
    }
    Ok(())
}

/// Make a new file or folder of `kind` named `name` (the extension added
/// unless it has it) in `folder`, made too if it's missing. Returns its
/// path; an error, with nothing written, for an invalid name or one taken.
pub fn create_new(kind: NewFileKind, folder: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    check_name(name)?;
    let file_name = match kind.extension() {
        Some(extension)
            if !Path::new(name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(extension)) =>
        {
            format!("{}.{}", name, extension)
        }
        _ => name.to_string(),
    };
    let path = folder.join(&file_name);
    if path.exists() {
        return Err(format!("'{}' is there already", file_name));
    }
    fs::create_dir_all(folder).map_err(|e| format!("Can't make {}: {}", folder.display(), e))?;
    if kind == NewFileKind::Folder {
        fs::create_dir(&path).map_err(|e| format!("Can't make {}: {}", file_name, e))?;
        return Ok(path);
    }
    let stem = Path::new(&file_name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    // A file appearing meanwhile isn't overwritten
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| format!("Can't make {}: {}", file_name, e))?;
    file.write_all(kind.template(&stem).as_bytes())
        .map_err(|e| format!("Can't write {}: {}", file_name, e))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_files_get_their_extension_and_template() {
        let dir = tempfile::tempdir().unwrap();
        let scripts = dir.path().join("assets").join("scripts");
        let script = create_new(NewFileKind::Script, &scripts, " enemy ").unwrap();
        assert_eq!(script, scripts.join("enemy.lua"));
        let source = fs::read_to_string(&script).unwrap();
        assert!(source.starts_with("-- enemy: "), "{}", source);
        assert!(source.contains("function update(scene_id, entity_id)"));
        assert_eq!(rust_2d_game_engine::scripting::check_syntax(&source), None);

        // The extension given, kept; data files are an empty object
        let data = dir.path().join("assets").join("data");
        let levels = create_new(NewFileKind::DataFile, &data, "levels.JSON").unwrap();
        assert_eq!(levels, data.join("levels.JSON"));
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&levels).unwrap()).unwrap();
        assert_eq!(json, serde_json::json!({}));

        let folder = create_new(NewFileKind::Folder, &scripts, "enemies").unwrap();
        assert!(folder.is_dir());
        assert_eq!(
            NewFileKind::Script.default_folder(dir.path()),
            dir.path().join("assets").join("scripts")
        );
    }

    #[test]
    fn test_bad_names_and_names_taken_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        create_new(NewFileKind::Script, folder, "player").unwrap();
        std::fs::write(folder.join("player.lua"), "-- mine").unwrap();
        let taken = create_new(NewFileKind::Script, folder, "player.lua").unwrap_err();
        assert!(taken.contains("there already"), "{}", taken);
        assert_eq!(
            fs::read_to_string(folder.join("player.lua")).unwrap(),
            "-- mine"
        );
        for bad in ["", "  ", "..", "a/b", "a\\b", "what?", "con:", "end."] {
            assert!(
                create_new(NewFileKind::DataFile, folder, bad).is_err(),
                "{:?}",
                bad
            );
        }
        assert_eq!(
            fs::read_dir(folder).unwrap().count(),
            1,
            "nothing else made"
        );
    }
}

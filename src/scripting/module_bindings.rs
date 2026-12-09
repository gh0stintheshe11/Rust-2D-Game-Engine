//! What scripts read from the project besides their own files: modules
//! (`require`) and data files (`load_json`, `load_text`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use super::LuaScripting;
use super::save_bindings::to_lua;
use crate::project::ProjectManager;

/// The project folder modules are in: `require("enemies.ai")` runs
/// `assets/scripts/enemies/ai.lua`, or `assets/scripts/enemies/ai/init.lua`.
pub const MODULE_FOLDER: &str = "assets/scripts";

/// The project folder data files are read from, which exports copy.
pub const DATA_FILE_FOLDER: &str = "assets";

/// The file `require(name)` runs, under `root` (the project's
/// [`MODULE_FOLDER`]): dots or slashes separate folders (`enemies.ai`,
/// `enemies/ai`), a trailing `.lua` is allowed, and a folder's `init.lua`
/// stands for the folder. It must be inside `root`, links included.
fn module_path(root: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.strip_suffix(".lua").unwrap_or(name);
    let parts: Vec<&str> = name.split(['.', '/']).collect();
    let valid = parts
        .iter()
        .all(|part| !part.is_empty() && !part.contains(['\\', ':', '\0']));
    if !valid {
        return Err(format!(
            "not a module name: modules are named like \"util\" or \"enemies.ai\" (files in {})",
            MODULE_FOLDER
        ));
    }
    let base = parts
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part));
    let mut file = base.clone().into_os_string();
    file.push(".lua");
    let found = [PathBuf::from(file), base.join("init.lua")]
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| {
            let shown = parts.join("/");
            format!(
                "no {0}/{1}.lua or {0}/{1}/init.lua in the project",
                MODULE_FOLDER, shown
            )
        })?;
    if !is_inside(&found, root) {
        return Err(format!(
            "{} leads out of the project's {} folder",
            found.display(),
            MODULE_FOLDER
        ));
    }
    Ok(found)
}

/// Whether `path`, links followed, is in the folder `root`.
fn is_inside(path: &Path, root: &Path) -> bool {
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(path), Ok(root)) => path.starts_with(root),
        _ => false,
    }
}

/// The bytes of the data file at `path`, project-relative and in the
/// project's [`DATA_FILE_FOLDER`] (`assets/data/items.json`), without a
/// leading byte order mark. `project` is the project folder.
fn read_data_file(project: &Path, path: &str) -> Result<Vec<u8>, String> {
    let components: Vec<Component> = Path::new(path)
        .components()
        .filter(|part| *part != Component::CurDir)
        .collect();
    let in_assets = !path.contains('\\')
        && components.len() > 1
        && components[0] == Component::Normal(OsStr::new(DATA_FILE_FOLDER))
        && components
            .iter()
            .all(|part| matches!(part, Component::Normal(_)));
    if !in_assets {
        return Err(format!(
            "only files in the project's {0} folder can be read, by paths like \
             \"{0}/data/items.json\" (exports copy that folder)",
            DATA_FILE_FOLDER
        ));
    }
    let file = components
        .iter()
        .fold(project.to_path_buf(), |file, part| file.join(part));
    if !file.is_file() {
        return Err("no such file in the project".to_string());
    }
    if !is_inside(&file, &project.join(DATA_FILE_FOLDER)) {
        return Err(format!(
            "the file leads out of the project's {} folder",
            DATA_FILE_FOLDER
        ));
    }
    let mut bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        bytes.drain(..3);
    }
    Ok(bytes)
}

impl LuaScripting {
    pub(crate) fn register_module_bindings(&mut self) -> Result<(), mlua::Error> {
        let globals = self.lua.globals();
        // The project's folder as the session starts (the current folder
        // without one, like asset paths). Modules' paths name their chunks,
        // which breakpoints go by: they're joined part by part, like the
        // paths of the files the editor lists
        let project = ProjectManager::get_project_path()
            .map(PathBuf::from)
            .unwrap_or_default();
        let root = MODULE_FOLDER
            .split('/')
            .fold(project.clone(), |path, part| path.join(part));

        // require(name) -> the module's value: the file runs once a
        // session (and again when it changes), in an environment of its
        // own; its value is what it returns, or its top-level variables
        let runner = self.runner.clone();
        // Names already found, so requiring one again costs no file checks
        let found: RefCell<HashMap<String, PathBuf>> = RefCell::default();
        let require = self.lua.create_function(move |lua, name: String| {
            let known = found.borrow().get(&name).cloned();
            let path = match known {
                Some(path) => path,
                None => {
                    let path = module_path(&root, &name).map_err(|e| {
                        mlua::Error::runtime(format!("require(\"{}\"): {}", name, e))
                    })?;
                    found.borrow_mut().insert(name.clone(), path.clone());
                    path
                }
            };
            runner.require(lua, &path, &name, &root)
        })?;
        globals.set("require", require)?;

        // load_json(path) -> the JSON file's value as Lua: objects become
        // tables with string keys, arrays lists, null nil. Read every call
        let data_project = project.clone();
        let load_json = self.lua.create_function(move |lua, path: String| {
            let error = |e: String| mlua::Error::runtime(format!("load_json(\"{}\"): {}", path, e));
            let bytes = read_data_file(&data_project, &path).map_err(error)?;
            let json: serde_json::Value = serde_json::from_slice(&bytes)
                .map_err(|e| error(format!("invalid JSON: {}", e)))?;
            to_lua(lua, &json)
        })?;
        globals.set("load_json", load_json)?;

        // load_text(path) -> the file's text. Read every call
        let load_text = self.lua.create_function(move |lua, path: String| {
            let bytes = read_data_file(&project, &path)
                .map_err(|e| mlua::Error::runtime(format!("load_text(\"{}\"): {}", path, e)))?;
            lua.create_string(bytes)
        })?;
        globals.set("load_text", load_text)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_module_names_map_to_files_in_the_scripts_folder() {
        let guard = tempfile::Builder::new()
            .prefix("rust2d_modules_")
            .tempdir()
            .unwrap();
        let root = guard.path().join("scripts");
        std::fs::create_dir_all(root.join("enemies").join("boss")).unwrap();
        std::fs::write(root.join("util.lua"), "").unwrap();
        std::fs::write(root.join("enemies").join("ai.lua"), "").unwrap();
        std::fs::write(root.join("enemies").join("boss").join("init.lua"), "").unwrap();

        let found = |name: &str| module_path(&root, name);
        assert_eq!(found("util"), Ok(root.join("util.lua")));
        assert_eq!(found("util.lua"), Ok(root.join("util.lua")));
        let ai = root.join("enemies").join("ai.lua");
        assert_eq!(found("enemies.ai"), Ok(ai.clone()));
        assert_eq!(found("enemies/ai"), Ok(ai));
        assert_eq!(
            found("enemies.boss"),
            Ok(root.join("enemies").join("boss").join("init.lua"))
        );
        let missing = found("enemies.dragon").unwrap_err();
        assert!(
            missing.contains("assets/scripts/enemies/dragon.lua")
                && missing.contains("assets/scripts/enemies/dragon/init.lua"),
            "{}",
            missing
        );
        for odd in ["", "..", "../secret", "a..b", "/etc/passwd", "a\\b", "c:x"] {
            let error = found(odd).unwrap_err();
            assert!(error.starts_with("not a module name"), "{}: {}", odd, error);
        }
    }

    #[test]
    fn test_data_files_are_read_from_the_assets_folder_only() {
        let guard = tempfile::Builder::new()
            .prefix("rust2d_data_files_")
            .tempdir()
            .unwrap();
        let project = guard.path();
        std::fs::create_dir_all(project.join("assets").join("data")).unwrap();
        std::fs::write(project.join("assets").join("data").join("a.txt"), "hi").unwrap();
        std::fs::write(project.join("assets").join("bom.txt"), b"\xEF\xBB\xBFtext").unwrap();
        std::fs::write(project.join("project.epm"), "{}").unwrap();

        let read = |path: &str| read_data_file(project, path);
        assert_eq!(read("assets/data/a.txt"), Ok(b"hi".to_vec()));
        assert_eq!(read("./assets/data/a.txt"), Ok(b"hi".to_vec()));
        assert_eq!(read("assets/bom.txt"), Ok(b"text".to_vec()), "BOM dropped");
        assert_eq!(
            read("assets/data/missing.txt"),
            Err("no such file in the project".to_string())
        );
        for outside in [
            "project.epm",
            "assets",
            "assets/../project.epm",
            "assets\\data\\a.txt",
            "/etc/passwd",
            "scenes/main.json",
        ] {
            let error = read(outside).unwrap_err();
            assert!(error.starts_with("only files in"), "{}: {}", outside, error);
        }
        let absolute = project.join("assets").join("data").join("a.txt");
        assert!(read(&absolute.to_string_lossy()).is_err());
    }
}

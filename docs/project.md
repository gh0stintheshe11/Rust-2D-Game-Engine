# Projects (`src/project/`, `editor/src/project/`)

A **project** is a folder containing `project.epm`. The engine reads and
writes project files (`src/project/`); creating projects, importing assets
and building games are editor features (`editor/src/project/`).

## Layout

```
my_game/
├── project.epm              # settings (JSON): project_name, version, input_actions, display
├── scenes/scene_manager.json
├── assets/{images,sounds,scripts}/
├── Cargo.toml               # the game's cargo package
├── src/main.rs              # calls rust_2d_game_engine::player::run
├── saves/save.json          # save data of games played in the editor
└── .gitignore               # /target and /saves
```

Only `project.epm` is required: version control drops empty folders, so a
cloned project may lack some `assets/` folders, and the editor creates them on
import.

`project.epm` holds the project's name and version, and its input actions
(`ProjectMetadata::input_actions`, see [input.md](input.md#input-actions)),
left out when there are none:

```json
{
  "project_name": "My Game",
  "version": "1.0.0",
  "input_actions": {
    "jump": ["key:Space", "pad:a"],
    "down": {"bindings": ["key:S", "pad:left_y+"], "threshold": 0.7}
  }
}
```

An invalid binding fails the load with an error naming it.

It also holds the game's **display settings** (`ProjectMetadata::display`, a
`DisplaySettings`), each left out while it has its default value, and the
whole `display` object too:

```json
"display": {
  "window_size": [960, 540],
  "fullscreen": true,
  "resizable": false,
  "icon": "assets/images/icon.png",
  "pixel_art": true
}
```

- `window_size`: the size the game's window opens at, `MIN_WINDOW_SIDE` (64)
  to `MAX_WINDOW_SIDE` (8192) pixels a side (`check_window_size`); without
  it, the first scene's camera frame size.
- `fullscreen` (default false) and `resizable` (default true; the game
  scales to fit the window).
- `icon`: the window's icon, an image of the project, stored like scene
  files' paths; scaled down to 256 pixels a side at most.
- `pixel_art`: images are drawn unsmoothed, crisp at any scale (see
  [render.md](render.md#pixel-art)).

The editor edits them in Project → Display Settings…; `player::run` opens
the window as they say, reporting a size out of range or an icon that
doesn't load and leaving it out.

## Engine: `ProjectManager`

- `load_project_full(dir)` → `LoadedProject { metadata, scene_manager }`, and
  makes `dir` the current project. `load_project` / `save_project` handle
  `project.epm` alone; `save_project_full` saves both files.
- `save_scene_hierarchy` / `load_scene_hierarchy` handle
  `scenes/scene_manager.json`. Loading repairs what a hand-edited file may
  get wrong: ids that don't match their keys (`repair_ids`), and parents
  that can't be (`Scene::repair_hierarchy`: a parent missing from the
  scene, or a loop of parents, makes the entity top-level, reported as a
  warning).
- `set_project_path` / `get_project_path`: the current project, which script
  bindings resolve asset paths against (`resolve_asset_path`).
- `is_valid_project_directory(dir)`: `project.epm` exists.

### Paths

Asset and script paths are stored **relative to the project root with `/`
separators**, and resolved to absolute paths for this machine when loading.
In memory, entities hold absolute paths. Scene files written by older versions
contain absolute paths, possibly from another OS; they are remapped by
locating their `assets/` folder (Windows paths are recognized on Unix and vice
versa).

`project.epm` does not store the project's location (`ProjectMetadata::
project_path` is filled in on load), so a project can be moved or cloned
freely.

Tilemaps' tileset paths are converted like images, sounds and scripts.
`make_entity_paths_relative(entity, project)` and `resolve_entity_paths(entity,
project)` apply the same conversions to a single entity, e.g. for the editor's
entity clipboard: copied with project-relative paths, resolved against the
project it is pasted into.

### Saving

Files are written to a temporary file next to the target and then renamed
over it, so a crash mid-save can't leave a truncated project behind.

## Editor: `editor/src/project/`

- **`create_project(dir)`**: refuses existing non-empty folders, creates the
  layout above, a starter scene (active, with a camera), the default input
  actions (`InputActions::defaults()`), and the game's cargo package. The package name is derived from the folder name (prefixed with
  `game_` when it would start with a non-letter or clash with a reserved
  name). The engine dependency is the local engine checkout the editor was
  built from when it exists, otherwise the engine release matching the
  editor's version (`git = <repository>, tag = "v<version>"`), so editors
  downloaded from GitHub releases create buildable projects.
- **`import_asset(project, file, type)`**: checks the extension (images:
  png/jpg/jpeg/gif, sounds: wav/mp3/ogg/flac, scripts: lua), copies the file into
  `assets/<type>/`, refuses name collisions, and returns the project-relative
  path.
- **`build_project(project)`**: runs `cargo build --release --target-dir
  <project>/target` (cargo is also looked for in `~/.cargo/bin` when it isn't
  on the editor's PATH), streams the output to the console, and copies
  `assets/`, `scenes/` and `project.epm` (for the input actions) into
  `target/release/`, which is then a complete game folder. The game
  (`player::run`) reads its input actions from that `project.epm`; a game
  folder without one has none, and an invalid one is an error shown in the
  game's window. The engine's `LICENSE` and `NOTICE` are written to
  `target/release/licenses/rust-2d-game-engine/`: Apache-2.0 requires them to
  accompany the game. Licenses of the game's other dependencies are not
  collected (tools like `cargo-about` can do that).

## Known limitations

- One open project per process: the current project path is global.
- No format versioning or migrations for `project.epm` and scene files.
- Builds copy files into `target/release/` without removing stale ones.
- `import_asset` copies flat (no subfolders) and doesn't rename on
  collisions.

# Projects (`src/project/`, `editor/src/project/`)

A **project** is a folder containing `project.epm`. The engine reads and
writes project files (`src/project/`); creating projects, importing assets
and exporting games are editor features (`editor/src/project/`). A game is
its project files: the engine's player runs them, nothing is compiled.

## Layout

```
my_game/
├── project.epm              # settings (JSON): project_name, version, input_actions, display, global_scripts
├── scenes/scene_manager.json
├── assets/{images,sounds,scripts}/
├── saves/save.json          # save data of games played in the editor
├── export/<platform>/<game>/ # exported games
└── .gitignore               # /saves and /export
```

Projects made before games were exported without compiling also have a
`Cargo.toml` and `src/main.rs`; nothing uses them now.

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

`global_scripts` lists the game's **global scripts**, which run for the
whole game, in every scene (see [scripting.md](scripting.md#global-scripts)),
in the order their hooks run, stored like scene files' paths; left out when
there are none. `ProjectMetadata::global_script_paths` gives their files.

```json
"global_scripts": ["assets/scripts/game.lua", "assets/scripts/ui/hud.lua"]
```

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
  layout above, a starter scene (active, with a camera) and the default
  input actions (`InputActions::defaults()`); the project's name is the
  folder's.
- **`import_asset(project, file, type)`**: checks the extension (images:
  png/jpg/jpeg/gif, sounds: wav/mp3/ogg/flac, scripts: lua), copies the file into
  `assets/<type>/`, refuses name collisions, and returns the project-relative
  path.
- **Exporting** (`export.rs`) puts a game together in
  `export/<platform>/<game>/` (`export_folder`; the game's name with the
  characters file systems refuse replaced): the engine's **player**
  (`rust-2d-game-player`, the `player/` package) copied as the game's
  executable, named after it (`.exe` on Windows), the project's data
  (`project.epm`, `scenes/`, `assets/`) in `data/`, and the engine's
  `LICENSE` and `NOTICE` in `licenses/rust-2d-game-engine/` (Apache-2.0
  requires them to accompany the game). Nothing is compiled, so exporting
  takes seconds and doesn't need Rust. A game exported there before is
  replaced; a folder holding anything else is left alone (`export_game`).
- **Players** are found by `find_player(platform)`: next to the editor,
  under the release's names (`rust-2d-game-player-linux-x86_64`,
  `-windows-x86_64.exe`, `-macos-aarch64`), so an editor with the three
  players beside it exports for the three platforms; and for the editor's
  own platform, as cargo names it (`rust-2d-game-player`), next to the
  editor or in the engine checkout it was built from (`target/release` or
  `target/debug`). An editor run from a checkout without one builds it
  (`build_player`: `cargo build --release -p rust-2d-game-player`, with
  `--features gamepads` when the editor has that feature, see
  [input.md](input.md#gamepads); its output in the console's Debug tab).
  Releases publish each platform's player beside its editor, built with
  that feature.
- **The player** (`player::run_project`, see [runtime.md](runtime.md))
  runs the game in the `data` folder next to it, or one given on its
  command line (`rust-2d-game-player my_game/`), titled with the project's
  name, which also names its save data folder. Its input actions, display
  settings and global scripts come from that `project.epm`; an invalid one
  is an error shown in the game's window.

## Known limitations

- One open project per process: the current project path is global.
- No format versioning or migrations for `project.epm` and scene files.
- Exported games are a folder: no macOS app bundle, no executable icon
  (the window has the project's icon), no single packed data file, and the
  game's data is readable as is.
- `import_asset` copies flat (no subfolders) and doesn't rename on
  collisions.
- An editor run from a checkout exports with the player already built there
  as it is: it may be older than the engine, or, on Linux, built without
  the `gamepads` feature.

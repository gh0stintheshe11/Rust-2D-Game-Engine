# Changelog

All notable changes to this project are documented here. The format is based
on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/) (while on 0.x, minor
versions may contain breaking changes).

## [Unreleased]

### Added

- Scripts share code through modules: `require("util")` runs
  `assets/scripts/util.lua` once a session and gives what it returns (or
  its top-level variables), and `require("enemies.ai")` one in a folder.
  An edited module reloads, and so do the scripts that required it.
- Scripts read a game's data files from the project's assets:
  `load_json(path)` as Lua tables, `load_text(path)` as a string. The
  script editor opens `.json` files (checked as JSON), `.txt` and `.csv`
  from the file browser.
- Games quit and change their window from scripts, for title and settings
  menus: `quit()` closes an exported game (in the editor, it stops the
  game), `set_fullscreen` / `is_fullscreen` and `set_window_size` /
  `get_window_size` change and read its window, and `set_cursor` picks the
  mouse cursor over the game, or hides it. In the editor, the window
  requests are only what scripts are told, so settings menus can be tried.
- New scripts, data files and folders from the editor's file browser:
  ➕ in its header makes them where they usually go (`assets/scripts`,
  `assets/data`), a folder's right-click menu in that folder. A script
  starts from a template with `init` and `update`, a data file as an empty
  JSON object, and either opens in the script editor.
- Shadows: an entity or tilemap with `casts_shadow` (the inspector's
  Shadow caster preset) blocks the 2D lights. It's lit itself, and its
  shadow falls behind it: a crate's behind its rectangle, the ground's
  under its top row of tiles. Lights over occluders are drawn over the
  area they reach, worked out each frame.
- Sounds in the world: `play_sound(path, { x = 100, y = 200 })` plays a
  sound at a place, `{ follow = entity_id }` where an entity is, following
  it. It's louder the nearer it is to the middle of the camera's frame,
  silent `max_distance` away (two frame widths unless given), and panned
  to its side; `set_sound_position` moves it. A looping sound following
  an entity stops when the entity is removed.
- Parallax layers: an entity with a `parallax` attribute (the inspector's
  Parallax preset) moves across the screen that many times as far as the
  scene as the camera moves, 0.5 half as far for hills far away, 0 not at
  all for the sky, more for what's in front; its children move with it.
  `repeat_x` and `repeat_y` (the Repeat preset) repeat a sprite side by
  side across the whole view: an endless background.
- Global scripts run for the whole game, in every scene, rather than for
  an entity: a game manager, a HUD, a pause menu. The project lists them
  (Project → Global Scripts…, `global_scripts` in `project.epm`); each runs
  as one instance with its own `self` from Play to Stop: `init` once,
  `on_scene_start` when each scene starts, before its scripts, and `update`
  every frame after them. Other scripts call them by name,
  `send("game", "add_score", 10)`, and their timers go on across scenes.
- Characters: an entity with `is_character` (the inspector's Character
  preset) moves by its velocity and gravity through the world, so a
  platformer's player is a few lines of script. It stands on the ground
  (`is_on_floor`, `get_floor`), walks up and down slopes up to its
  `max_slope` as fast as on the flat, up steps up to its `step_height`,
  follows the ground down (`ground_snap`), stops at walls and ceilings
  (`is_on_wall`, `get_wall`, `is_on_ceiling`), rides moving platforms,
  lands on one-way platforms from above and drops through them, and pushes
  crates. The frame benchmark has a `characters` scenario.
- Each entity has its own variables in its scripts: `self`. Entities
  running the same script file used to share all its variables, so scripts
  kept per-entity state in tables keyed by `entity_id`. Now every entity
  runs each of its scripts as an instance with its own `self` table
  (holding `self.entity_id` and `self.scene_id` to start with), which every
  function of the file sees while that instance runs, timer and tween
  callbacks included. Top-level variables are still shared by the file's
  entities. Files that don't mention `self` cost nothing more; those that
  do, about 90 ns a call.
- An entity can run several scripts (`Entity::scripts`), each as an
  instance of its own, in order: a `health.lua` on the player and on every
  enemy, beside each one's own script. The editor's hierarchy lists them
  and attaches more; scripts add and remove them with `add_script` and
  `remove_script` (the timers and tweens of a removed one stop).
- `send(entity_id, "hit", 10)` calls a function another entity's script
  defines, as that entity's instance, and returns what it returns; nothing
  happens when none defines it. An entity spawned this frame runs its
  `init` first, so `send(spawn(...), "launch", 300)` works.
- Entities can be hidden or set aside (`Entity::visible`, `Entity::active`,
  switched in the inspector, or by scripts with `set_visible` and
  `set_active`). A hidden entity still plays; an inactive one isn't drawn,
  its physics body is disabled (`PhysicsEngine::set_enabled`), its scripts'
  hooks and `init` wait, and its animations and emitters stand still, while
  functions `send` calls on it and its timers still run: pools of bullets,
  doors, pickups that come back. The editor shows such entities faded in
  the scene view (`RenderEngine::set_show_hidden`) and the hierarchy.
- Tags: labels on entities (`Entity::tags`), edited in the inspector or with
  `add_tag`, `remove_tag`, `has_tag` and `get_tags`, and
  `find_entities(scene_id, {tag = "enemy", name = ...})` to find an
  entity group in the scene's order.
- Area queries: `query_point`, `query_rect` and `query_circle` return the
  entities whose colliders are there, nearest first, optionally only those
  with a tag, leaving one out, or counting trigger zones too
  (`PhysicsEngine::query_point` and friends, with `QueryOptions`).
- Pausing and slow motion: `set_time_scale(scale)`, from 0 (paused) to 10,
  scales game time (physics, timers, tweens, animations, particles, the
  camera) while `update` hooks still run every frame, for pause menus,
  which animate with the new `real_delta_time`. Scene transitions go on in
  real time.
- A `fixed_update(scene_id, entity_id)` hook, run before every physics
  step, at the physics' fixed rate, for physics code that must not depend
  on the frame rate. It costs nothing when no script has one.
- `GameRuntime::physics_engine` lends out the physics world.
- Parents and children: an entity can be put under another
  (`Entity::parent`), its `x`, `y`, `rotation` and `z` then relative to its
  parent's, so it moves, turns and is drawn with it, and is active and
  visible only while its parent is: a hat on the player, a turret on a
  tank, a camera under the player that follows it. In the editor's
  hierarchy, entities show under their parents and are dragged onto
  others (or onto their scene, to make them top-level); entity menus have
  Add Child Entity… and Make Top-Level, the inspector links a child's
  parent, and duplicating, copying, pasting and deleting take what's under
  an entity along (a copied child is pasted top-level, where it was in the
  world). Scripts use `set_parent`, `get_parent`, `get_children`,
  `get_world_position`, `set_world_position` and `get_world_rotation`;
  `spawn` copies a template with everything under it, and `remove_entity`
  removes it all, running the `on_destroy` hooks parents first. A fixed or
  kinematic child's body is carried by its parent (pushing what it meets;
  a kinematic one also moves at its own velocity relative to it), a
  dynamic one moves on its own in the world. `Scene` gains
  `world_transform`, `set_parent`, `attach`, `subtree`, `copy_subtree`,
  `detached_subtree_entities`, `repair_hierarchy` (run when a project
  loads) and friends, `PhysicsEngine` `add_scene_entity` and
  `refresh_bodies`.
- Display settings (Project → Display Settings…, kept in `project.epm` as
  `display`): the size the game's window opens at, whether it's resizable
  or opens fullscreen, its icon, and pixel art, which draws images
  unsmoothed, crisp at any scale (`RenderEngine::set_pixel_art`; the editor
  draws them so too). Exported games open as they say
  (`ProjectMetadata::display`, `DisplaySettings`).
- Games' own fonts: `draw_text` and `button` take a `font` option, a `.ttf`
  or `.otf` file of the project, which falls back on the default font for
  characters it lacks (`render::GameFonts`). `measure_text(text, {size,
  font})` gives how big a text is drawn, to center it or fit a box to it.
- Drawing in the world: `draw_text`, `draw_rect`, `draw_image` and the new
  `draw_line` and `draw_circle` take `world = true`, which places them in
  world units, moving and zooming with the sprites: labels and health bars
  over enemies, aim lines, ranges. They're drawn over the sprites, under
  what's drawn over the game (`LuaScripting::world_drawings`, `HudLine`,
  `HudCircle`).
- The viewport turns and scales the selected sprite: a handle above it
  turns it around its middle (by 15° steps with Shift), one at its
  corner scales it around its middle (keeping its proportions with
  Shift). Its outline turns with it.
- Assets are dragged from the file browser: an image dropped on the
  viewport becomes a sprite there, a sound or a script dropped on an
  entity (in the viewport or the hierarchy) is attached to it, and an
  image dropped on a scene becomes a sprite in its camera frame. Files
  dragged from the system onto the editor are imported into the project
  first.
- Several entities can be selected: Ctrl+click (Cmd+click on macOS) in the
  viewport or the hierarchy adds an entity to the selection or takes it
  out, and dragging over empty space in the viewport draws a box that
  selects what it touches (with Ctrl, besides what's selected). Dragged,
  they move together; Duplicate, Copy, Paste and Delete take them all
  (the confirmation says how many); dragged in the hierarchy, they go
  under another entity together. The inspector shows the last one
  selected.
- Slopes: a tile of a tilemap can be a 45° slope or a gentle one, rising a
  cell over two as a lower and an upper half, up to the right or the left
  (`TileCollision::SlopeUpRight` and friends, with `shape` and `surface`).
  The editor sets the brush's tile to one, marks slopes in the palette with
  their line, and outlines their colliders. A map with slopes has its solid
  tiles and slopes in one compound collider whose inner edges don't catch
  bodies sliding over them, made again when its tiles change (about 1.2 µs
  per tile of the map); a map without slopes keeps its voxels.
- A `rounded` collider shape (`collider_shape`, and a Rounded collider
  preset): a rectangle with rounded corners, which glides over edges and
  onto slopes more smoothly, for characters.
- `raycast` gives the normal of the surface it hits (`normal_x` and
  `normal_y`; `RayHit::normal`), which says how steep the ground is, and
  `set_gravity_scale(entity_id, scale)` changes how strongly gravity pulls
  a body while the game plays (`PhysicsEngine::set_gravity_scale`).
- Stamps and a line tool for tilemaps: the palette is laid out as the
  tileset, and dragging across its tiles makes the rectangle they span the
  brush, painted as the tiles are laid out (a tree, a house): whole and side
  by side along a stroke, repeated over a rectangle or a fill. The Line
  tool (L) paints the straight line dragged out. `Tilemap::fill_rect_with`
  and `flood_fill_with` fill with a pattern.
- Terrains (auto-tiling): a tilemap's terrain is a set of its tileset's
  tiles that fit together, each marking the neighbors it connects to (the
  inspector's ➕ Terrain, then clicking the tiles' thirds in the palette).
  Painting with a terrain gives each cell the tile that best fits the cells
  around it, edges, corners and inner corners, and fits theirs again; a
  terrain eraser digs cells out the same way. Tiles can join a terrain
  instead, counted as it but never painted (slopes on a hill). Scripts dig
  and build with `set_terrain` and read `get_terrain`; in Rust,
  `Tilemap::paint_terrain`, `fill_rect_terrain` and `flood_fill_terrain`,
  with `Terrain`, `TerrainTile` and `TileNeighbors`. Scene files keep a
  tilemap's terrains.
- Prefab instances: an entity copied and pasted into a scene with Paste as
  Instance is a copy of it, and everything under it, that follows it. Change
  the template and its instances change too, except what was changed on
  each, which the editor tells apart by itself (moving one, typing in the
  inspector, painting its tilemap); entities added under the template come
  to its instances, and those taken away go. The hierarchy marks instances
  with 🔗; the inspector selects the template, unlinks the instance, and
  lists what it changed, each with ↺ to follow the template again. Scene
  files keep the links (`Entity::prefab`, a `PrefabLink`); the game sees
  ordinary entities.
- Text fields: `text_field(id, x, y, width, height, {text = name})` draws a
  box the player types into, returning its text, whether Enter (or gamepad
  A) submitted it, and whether it has the focus. It joins the buttons'
  focus (a click, Tab and the arrows up and down; Esc or a click beside it
  leaves it), takes pasted text and an input method's (Chinese, Japanese),
  and keeps the keyboard from the game's key checks and actions while it
  has it. `InputHandler::text_edits` and `withhold_keyboard` are the Rust
  side.
- Joints: a body can be held to another, or to a point in the world, by a
  hinge (doors, wheels, pendulums), a slider (lifts), a rope, a spring or a
  weld, with angle or distance limits and motors. Entities get one from
  their `joint` attributes (presets in the inspector, `joint_to` naming the
  other entity, so a prefab's copies join among themselves); scripts add,
  remove and drive them (`add_joint`, `remove_joint`, `set_joint_motor`,
  `get_joint`). The editor draws where each goes, and the collider debug
  view the joints of the running game.
- Game UI widgets for menus and settings screens: `slider`, `checkbox`,
  `dropdown` (its list opens over everything, opaque, scrolls when long,
  and keeps the pointer from the widgets under it), `list` (scrolled by the wheel;
  only the rows in view are read, so long lists are cheap) and `label`,
  beside `button` and `text_field`. Each returns its value and whether the
  player changed it, and works with the mouse, the keyboard and gamepads:
  the focus reaches them all, and a focused slider keeps the left and right
  arrows, a list or open dropdown the up and down ones. Layouts place
  widgets given no position: `ui_layout(x, y, width, options)` ...
  `ui_end()` in a column, or a row (`direction = "row"`, `columns` to share
  its width), nested, with `spacing`, `padding`, `ui_space()` and a panel
  behind (`background`). `ui_style(options)` sets what widgets look like
  (text size and color, backgrounds, accent, corners, outlines, focus
  outline, font, sizes in layouts) unless their own options say otherwise.
  The frame bench has a `ui_widgets` scenario: 100 widgets cost about
  0.13 ms of scripts and 0.08 ms of painting a frame.
- A GPU renderer (wgpu, through egui-wgpu's paint callbacks) draws scenes
  in the editor and in exported games, with effects set by attributes:
  sprites, tilemaps and particles blend with what's under them as `blend`
  says (`alpha`, `add` for glows, `multiply` for shadows, `screen`); a
  `shader` attribute draws a sprite with a WGSL file of the project
  (`fn fragment(input: SpriteInput) -> vec4<f32>`, given four numbers and
  the time), checked before the GPU sees it, errors reported with the
  file's line, and reloaded when the file changes; entities with a
  `light_radius` (`light_color`, `light_intensity`) light the scene once
  its camera has an `ambient_light` (empty, lighting is off, so a scene
  can have it for scripts to set); and the camera's `post_...`
  attributes post-process the frame: pixelate, bloom, brightness, contrast
  and saturation, a post shader of the game's (`fn post(input:
  PostInput)`), vignette. The inspector's Add Feature menu has presets for
  them (Sprite > Blend mode, Effects > Light and Shader, a Camera group).
  Without a GPU (tests, headless) the egui painter draws as before, and
  additive blending. `FRAME_BENCH_GPU=1` makes the frame bench measure the
  GPU renderer's CPU side: 2000 particles take 0.18 ms instead of 0.29.
- Keyframe animation: clips are files (`.anim`, JSON) whose tracks move an
  entity's attributes, and its children's by name (cutout characters),
  through keyframes, each easing to the next (the tweens' eases, or
  `step`); numbers, vectors and colors blend, other values hold. An entity
  plays the clip its `clip` attribute names (`clip_time`, `clip_speed`,
  `clip_loop`), its body moving with it; clips' events (and `finished`,
  at the end of one that doesn't loop) call the scripts'
  `on_animation_event(scene_id, entity_id, event, clip)`. Scripts play
  clips with `play_clip` and stop them with `stop_clip`. The editor's
  Animation window (View → Panels) makes a clip for the selected entity
  and edits it on a timeline: tracks, keys recorded from the entity's
  values at the playhead, easing, events, its length and looping, played
  and scrubbed in the viewport; edits are saved at once, and a game
  playing the clip picks them up.
- Pathfinding: `find_path(scene_id, from_x, from_y, to_x, to_y [,
  options])` gives scripts the shortest way between two places as a list
  of points, by A* over a tilemap's cells (empty and passable tiles) or
  over cells of `cell` units no collider blocks (but sensors and those
  `ignore`d), four ways or eight without cutting corners, every cell's
  middle or only where it turns; `max_cells` bounds the search. Rust code
  uses `pathfinding::find_path` with any grid.
- UI elements, placed in the editor: an entity whose `ui` attribute is
  `panel`, `label`, `button`, `image` or `bar` is drawn as the game's UI,
  in the camera frame (its `x` / `y` from the frame's corner, or a UI
  parent's; `ui_size`), looking as its attributes say (`text`,
  `text_size`, `text_color`, `align`, `color`, `accent`, `outline`,
  `radius`, `value`, `opacity`), under what scripts draw. Buttons work as
  the `button` widget's (pointer, focus, Enter, gamepad A): clicked, they
  call their scripts' `on_click(scene_id, entity_id)`, and `ui_clicked`
  says so. The editor draws UI elements in the camera frame of its scene
  view, where a click selects one, a drag moves it (on the grid unless
  Shift is held) and its corner sizes it; Add Feature → UI makes them
  (`render::ui_elements`).
- Texture atlases: an entity whose `atlas` attribute names a packer's JSON
  (TexturePacker's, Aseprite's or most others' "JSON hash" or "JSON
  array") shows one of its frames, cut from its image, by `frame_name` or
  by number (`frame`). Frames trimmed of their transparent edges are drawn
  where they go in their whole size, which is the sprite's (and its
  body's), mirrored and turned with it, so they stand still from frame to
  frame. `animation` (and `play_animation`) may name one of the atlas's
  tags (Aseprite's): its frames play in its direction, each for its
  duration. The editor imports an atlas with its image (Import → Import
  Atlas, or dropped on the window), gives it to an entity (dropped on it,
  or chosen in the inspector's Atlas section, after the Atlas sprite
  preset), and shows its frames as thumbnails to pick from and its tags to
  play (`render::atlas`).
- Animation state machines: an animator file (`.animator`) names an
  entity's states, the clip each plays (its speed, whether it loops) and
  the transitions between them, from a state or from any. An entity plays
  the one its `animator` attribute names: each frame, the first transition
  from its state whose conditions on its attributes hold (`grounded`,
  `!grounded`, `speed > 10`, `mode == run`; optionally waiting for the
  clip's end, optionally consuming Boolean triggers) is taken, and the next
  state's clip blends in over the transition's `blend`; its
  `animator_state` attribute names the state, and scripts set it to send
  the entity elsewhere. The editor's Animator window (View → Panels) shows
  the selected entity's state machine as a graph of states and
  transitions, which it makes and edits, and lights the state the entity
  is in while the game plays (`animation::{Animator, Animators,
  Condition}`).
- Debugging the game in the editor: the Debugger window (View → Panels)
  profiles its frames (scripts, fixed scripts, physics, animation,
  painting; the last 240 frames' graph) and, when asked, each script
  file; lists its entities live, their attributes editable while it runs;
  and shows breakpoints. A click on a line number in the script editor
  (or F9) sets a breakpoint: the game pauses after a frame reaching it,
  showing the line and the calls that led there (each opening its line),
  to resume or step a frame at a time. `GameRuntime::profile`,
  `set_script_profiling`, `set_breakpoints`, `breakpoint`, `step` and
  `set_entity_attribute` are the engine's side; profiling the frame costs
  nothing measurable.
- `render::offscreen::Offscreen` draws egui frames without a window,
  through egui-wgpu the way eframe draws them (the GPU renderer included),
  into images, on any GPU wgpu finds, software ones too. Tests check a
  game's pixels through it, and save frames of games and of the editor as
  PNG files when `SCREENSHOT_DIR` is set.

### Changed

- Exporting a game no longer compiles anything: Project → Export Game copies
  the engine's player (`rust-2d-game-player`, a new program of the
  workspace), named after the game, with the project's data in a `data`
  folder next to it, into `export/<platform>/<game>/`, in seconds and
  without Rust installed. The editor exports for each platform whose player
  is next to it (releases publish them: `rust-2d-game-player-<platform>`);
  run from a checkout, it builds its own platform's. A game exported again
  is replaced, not merged with what was there. New projects are data only:
  no `Cargo.toml` or `src/main.rs`. `player::run_project` runs a project
  folder, titled with its name.
- Hilltop Hop has settings on its title screen, made with the widgets in a
  layout and kept between runs: the music's and the sounds' volumes, a
  night (lanterns, the player, the gems and the flags light the level,
  with bloom and a vignette), how many hearts a round starts with, and
  fullscreen; its Quit button leaves the game. A platform moves across a
  pit on a keyframe clip, and the player rides it; lanterns hang from lamp
  posts on hinges and swing as the player brushes past. Space or gamepad
  Start plays from the title screen (the up arrow and Esc no longer do:
  they move the focus and go back).
- Hilltop Hop has a hill with a gentle rise and 45° slopes, and its player
  walks them at full speed and stands on them without sliding: on the
  ground, it follows rays to the ground where it goes, without gravity.
  Pressing down drops it through a plank only on a plank.
- Hilltop Hop's ground is a terrain of grass and dirt, which its slopes
  join: painted with it in the editor, new ground gets grass on top and
  dirt under it, and the ground around fits itself to it.
- `drop_through_platforms` returns whether the body falls through any
  platform, `false` on solid ground (it returned whether the entity had a
  body; in scripts, nothing).
- `RayHit` has a `normal` field, and `ColliderShape` `RoundedRectangle`
  and `Slope` variants (breaking for Rust code making them or matching
  them exhaustively).
- Painting sprites takes about a third less time: 2000 sprites cost
  0.20 ms of CPU a frame instead of 0.32 ms in 0.8.0 (the frame bench), as
  the render engine's texture tables hash quickly and painting takes
  texture ids (`RenderEngine::egui_texture_id`) instead of copying egui's
  texture handles, which locks egui's texture manager each time.
- Hilltop Hop uses the new script features: each checkpoint keeps its
  state in `self`, tells the player where to come back with `send`, and
  shows "Checkpoint!" over its flag, drawn in the world on a box fitted
  with `measure_text`; gems run two scripts, `bob.lua` and `gem.lua`, and
  the level counts them by their `gem` tag; whatever is tagged `hazard`
  hurts; and the sky is under the camera instead of moved by a script.
- `ProjectMetadata` has a `display` field; `HudText` and `HudButton` a
  `font` field; `paint_hud` and `paint_texts` take a function giving the
  font family of a font file (breaking for Rust code making or painting
  them).
- `button` and `text_field` take their place in a layout when given no
  position, and their look from `ui_style`; a text field's corners follow
  the style's radius (8, instead of 6). `HudItem` has `Label` and `Clip`
  variants (breaking for Rust code matching it exhaustively).
  `InputHandler::key_presses` counts a key's presses with its repeats, and
  `set_game_scroll` / `get_scroll_screen_delta` carry the wheel's scroll in
  camera frame pixels.
- `Ease` and `EASES` live in the new `animation` module, which tweens and
  clips share; `scripting` still exports them.
- Scenes are painted with `RenderEngine::paint_scene` (a `SceneDraw`: the
  render queue, where it shows, its `scene_effects`), on the GPU renderer
  once `set_gpu` (or `GameRuntime::set_gpu`) gave it the window's
  `GpuTarget`. `RenderQueueEntry` has `blend` and `shader` fields, and
  `ParticleBurst` a `blend` field (breaking for Rust code making them).
  Reading blend modes and shaders costs the egui painter about 10 ns per
  sprite: 2000 sprites take 0.19 ms instead of 0.17.
- `Scene::delete_entity` deletes everything under the entity too, and
  refuses an entity the default camera is under.
- `Scene::is_active` and `Scene::is_visible` also ask the entity's parents.
- `PhysicsEngine::set_position` takes where the entity's top-left corner
  goes in the world (a top-level entity's `x`/`y`, as before).
- `Entity::script: Option<PathBuf>` is now `Entity::scripts: Vec<PathBuf>`,
  stored in scene files as `"scripts"`; files with the old `"script"` still
  load. `Entity::set_script` makes a script the entity's only one instead of
  failing when it had one, `remove_script` takes the script to remove, and
  `get_script` is gone (breaking for Rust code using them).
- `set_script` in scripts replaces all of an entity's scripts, and stops
  the timers and tweens of those it replaces.
- `on_destroy` runs only for entities removed from the playing scene.
- On Linux, gamepads are the `gamepads` cargo feature, off by default, so
  building no longer needs `libudev-dev` (`cargo run --features gamepads`
  reads them, and needs it). Windows and macOS builds always read
  gamepads. A build without them says so in the Input Actions window, and
  an editor built with the feature builds exported games' players with it.
- Script errors say where as `path:line:` (the end of a long path) instead
  of `[string "path…"]` cut short, which could hide the file's name.
- At night in Hilltop Hop, the ground casts shadows: the lanterns light
  its top row of tiles, not the earth under it.
- Hilltop Hop's gems, checkpoints and bricks sound where they are, panned
  to their side of the screen.
- Hilltop Hop's hills are a parallax layer (`parallax` on the `hills`
  entity) instead of being moved by the level's script every frame.
- Hilltop Hop's settings are applied, and M turns the music on and off,
  in every scene, by a global script (`game.lua`); M used to work on the
  title screen only.
- Hilltop Hop's player is a character: its script says how fast it runs
  and when it jumps, and the engine keeps it on the ground, up and down the
  hill and on the moving platform. Its feet are half a pixel above the
  ground (they were 2).

### Fixed

- A stereo sound's first few milliseconds played as mono, its left
  channel on both sides: each playback's output was added to the mixer
  before its sound was queued, and the mixer reads how many channels an
  output has when it's added.
- The Esc (or gamepad B) that closes a dropdown's open list is the
  dropdown's only: the game's key checks and actions saw it too, so a
  "back" action closed the menu along with the list. Keys pressed while a
  text field has the keyboard (the Esc that leaves it) stay withheld until
  released, instead of showing up as new presses on the next frame
  (`InputHandler::withhold_key`, `withhold_gamepad_button`).
- A kinematic body moved by a tween or a clip moves at the speed it's
  moved, so what rests on it is carried along and `get_velocity` says how
  fast it goes: a tweened platform left a box on it behind, and a script's
  character had no way to ride it. It stops when the tween or the clip
  stops moving it (`PhysicsEngine::drive`, `end_drive`).
- The editor's symbols (▶, ✖, ...) and those in games' text show on
  systems whose fonts lack them: egui's emoji and symbol fonts are bundled.
- The inspector shows an entity's images and sounds relative to the
  project, not by their full paths.
- A mouse press that starts on the game stays the game's until it's
  released: scripts saw the button released as soon as the pointer moved a
  few points with it held (dragging to aim, say), in the editor and in
  exported games.

## [0.8.0] - 2026-11-25

Game feel and polish: a camera that follows and shakes, transitions
between scenes, audio that fades, music that crossfades and volume groups
for settings menus, and tilemaps that fill rectangles and regions and
update their colliders a cell at a time (a changed tile costs 0.3 µs on a
map of any size). Hilltop Hop uses them all, and now has music. When
upgrading, note that `audio::PlayOptions` has new fields and is no longer
`Copy`, and that `LuaScripting::take_scene_change_request` returns a
`SceneChange`.

### Added

- The camera follows an entity: `camera_follow(entity_id, options)` keeps
  the scene's camera on it (on its physics body's middle), with `smoothing`
  (how far behind it lags, the same at any frame rate), a dead zone, an
  offset and `bounds` the frame stays inside, until the scene changes or
  `camera_follow(nil)`. `camera_shake(strength, seconds)` shakes it, fading
  out; the shake is added to the camera and taken off again, so it never
  builds up or fights a script moving the camera. The camera moves before
  the frame's updates, so backgrounds placed by it don't lag. `get_camera`
  returns a scene's camera. In Rust: `render::CameraRig`, and
  `PhysicsEngine::body_center`.
- Scene transitions: `change_scene(scene, {transition = "fade", seconds =
  0.5, color = "#000000"})` covers the camera frame with a color, changes
  the scene once it's covered, and uncovers the new one: a fade, or a wipe
  in one of four directions. Changes asked for while the frame is being
  covered are ignored. In Rust: `GameRuntime::change_scene_with`,
  `transition_coverage` and `render::Transition`.
- Audio fades, music and volume groups. Volumes fade on the audio thread,
  sample by sample, so fades are smooth at any frame rate:
  `play_sound(path, {fade_in = 2})`, `fade_sound(play_id, volume,
  seconds)`, and `stop_sound(play_id, seconds)` fading out before it stops
  (`AudioEngine::fade`, `stop_with_fade`). `play_music(path, {crossfade =
  1})` makes a file the music, which loops and crossfades into the next
  track, or plays on when it's the same file; `stop_music(seconds)` fades
  it out. Sounds belong to volume groups (`"sfx"` by default, `"music"` for
  music, or any name), which `set_group_volume` scales: settings menus.
  Mixing costs about 0.8 ns more per sample of each sound.
  `GameRuntime::audio` lends out the game's audio engine.
- Rectangle and fill tools for tilemaps. In the editor's paint mode, R
  drags out a rectangle, filled once the button is released, and F fills
  the cell clicked and every cell connected to it holding the same (a paint
  bucket), within the tiles' bounds; B is the brush. Each is one undo step.
  Scripts have `fill_tiles` and `flood_fill_tiles`, and Rust code
  `Tilemap::fill_rect` and `Tilemap::flood_fill`, which return the cells
  that changed.

### Changed

- Hilltop Hop's camera follows the player with `camera_follow` (a moment
  behind, within the level) and shakes when the player gets hurt or breaks
  a brick; both demos go between scenes through transitions. Hilltop Hop
  has music: a title track and a level track that crossfade, the level's
  quieter under the end screens, and a Music on / off setting.
- `LuaScripting::take_scene_change_request` returns a `SceneChange` (the
  scene and its transition) instead of the scene's id.
- Changing tiles while playing updates the tilemap's colliders cell by
  cell (`PhysicsEngine::update_tilemap_cells`) instead of rebuilding them:
  a changed tile costs about 0.3 µs, including the next physics step, on a
  map of any size, against 90 µs for Hilltop Hop's level and 4.7 ms for a
  map of 100,000 tiles. Tilemap colliders have no density (their bodies are
  fixed), which kept rapier from going through every tile after a change.
- `audio::PlayOptions` has `group` and `fade_in` fields and is no longer
  `Copy` (breaking for Rust code that constructs it without
  `..PlayOptions::default()`). Setting a sound's volume gets there over 5
  ms instead of jumping, so it doesn't click.

## [0.7.0] - 2026-11-25

Less code for everyday game logic: input actions, named controls bound to
keys and gamepads in the editor and rebound by players; timers and tweens
for scripts; and an `on_destroy` hook. Both demos use them, and Star
Catcher plays with a gamepad. When upgrading, Rust code that constructs
`ProjectMetadata` needs its new `input_actions` field.

### Added

- Input actions: named controls such as `jump` or `left`, each bound to
  keys, mouse buttons, gamepad buttons and stick or trigger directions, any
  gamepad or a given one (`key:Space`, `pad:a`, `pad2:start`,
  `pad:left_x-`). Scripts read them with `is_action_pressed`,
  `is_action_just_pressed`, `is_action_just_released`,
  `get_action_strength` (sticks hold an action part way) and
  `get_action_axis("left", "right")`, rebind them with
  `set_action_bindings` until the game stops, and build "press a key"
  menus with `get_just_pressed_binding`. A stick or trigger presses an
  action from a threshold of 0.5, or the action's own. Actions are kept in
  `project.epm` (`ProjectMetadata::input_actions`, `input::InputActions`),
  which builds now copy next to the game; new projects start with `left`,
  `right`, `up`, `down`, `jump` and `pause`. In the editor, Project →
  Input Actions edits them: press a key to bind it, or pick a mouse button
  or gamepad control from a menu.
- Timers and tweens for scripts: `after(seconds, fn)` and `every(seconds,
  fn)` call back on game time, `tween(entity_id, {x = 300, opacity = 0},
  seconds, options)` moves numeric attributes with an ease (quad, cubic,
  sine, back, elastic, bounce), a delay, a loop (restart or ping-pong) and
  an `on_done` callback, and `cancel(id)` stops either. They belong to the
  entity whose script made them, and stop when it's removed or the scene
  changes. `LuaScripting::timer_count` says how many are waiting.
- An `on_destroy(scene_id, entity_id)` hook: `remove_entity` runs it before
  the entity goes, so it can still read where the entity was.

### Changed

- Both demos read their controls through input actions, and Star Catcher
  plays with a gamepad too. Hilltop Hop's gems bob with a tween and sparkle
  from `on_destroy`, and a checkpoint's flag hops when reached.
- `ProjectMetadata` has an `input_actions` field (breaking for Rust code
  that constructs it).

## [0.6.0] - 2026-11-24

Platformer building blocks: tilemaps with one-way platforms and animated
tiles, particles, game UI, gamepads and save data, shown in a second demo
game, Hilltop Hop; faster frames; and in the editor, copy and paste, grid
snapping and an Add Feature menu. When upgrading, note that
`get_mouse_position()` now returns world coordinates, and that building on
Linux needs `libudev-dev`.

### Added

- Tilemaps: an entity can carry a grid of tiles drawn from a tileset image
  (`Entity::tilemap`, a boxed `scene::Tilemap`). Only the visible tiles are
  drawn, in one mesh; with `has_collision` the tiles form one voxel collider,
  so bodies slide along rows of tiles without catching on their edges.
  Scripts read and change tiles with `get_tile`, `set_tile` (which rebuilds
  the collider) and `get_tile_cell`. Scene files store a map as readable
  rows. In the editor, Create → Tilemap makes one, and its inspector section
  picks the tileset and offers a palette and a paint mode: left-drag paints
  in the viewport, one undo step per stroke.
- Tiles can be one-way platforms or passable: each tile of a tileset
  collides as solid (the default), as a platform that bodies land on but
  jump up through and walk through sideways, or not at all, for decoration
  (`Tilemap::set_tile_collision`; the editor sets it below the palette).
  Bodies passing through a platform don't collide with it, and
  `drop_through_platforms(entity_id)` lets a body fall through the
  platform it stands on (pressing down, in a platformer).
- Animated tiles: a tile of a tileset can show other tiles in turn, for
  water, torches or grass in the wind (`Tilemap::set_tile_animation`; the
  editor sets the frames and speed below the palette, and previews the
  selected tilemap). Cells keep their tile for collisions and scripts.
- Particles: an entity with `particle_*` attributes (Add Feature → Effects →
  Particles) gives off small sprites for sparks, smoke, dust or rain, with a
  rate, lifetime, velocity and spread, gravity, and size and color changing
  over their life; its image, if any, is their texture. Scripts fire bursts
  with `emit_particles`, which play out even when the emitter is removed
  right after. Up to 20,000 particles are simulated and drawn in a few
  batched meshes (10,000 cost about 0.35 ms per frame). The editor marks
  emitters in the viewport and previews the selected one.
- Game UI: scripts draw rectangles (`draw_rect`: panels, health bars),
  images (`draw_image`: icons, lives) and buttons over the game.
  `button(label, x, y, width, height)` returns true on the frame it's
  clicked, pressed and released on it, and shows hover and press states.
  Buttons work with a keyboard or a gamepad too: the arrow keys, Tab, the
  d-pad or the left stick move the focus among them, Enter or gamepad A
  press the focused one, and a `default` button has the focus when the
  buttons appear. Like `draw_text` they're laid out in camera frame
  pixels, and later drawings cover earlier ones.
  `InputHandler::get_mouse_press_screen_pos` tells where the left button
  went down.
- Gamepads: scripts read buttons (`is_gamepad_pressed`,
  `is_gamepad_just_pressed`, `is_gamepad_just_released`, with Xbox names
  like `"a"`, `"lb"` or `"up"`, and PlayStation ones) and axes
  (`get_gamepad_axis`: sticks with a round dead zone and +y down like the
  world, triggers from 0 to 1), on any pad or on pad n, and count pads with
  `get_gamepad_count`. Exported games and playtests in the editor read
  the system's gamepads through gilrs (`GameRuntime::set_gamepads`), and
  `GameRuntime::queue_gamepad_events` feeds gamepad events, e.g. from
  tests. Building on Linux now needs `libudev-dev`.
- Hilltop Hop, a second demo game: a platformer on a tilemap level with
  one-way platforms, breakable bricks, spikes, gems, checkpoints, swaying
  grass, particles, a title menu and HUD made with the game UI functions,
  and gamepad support (`demo/hilltop_hop`, `cargo run -p hilltop_hop`).
- `get_velocity(entity_id)` returns a body's velocity to scripts, so they
  can change one direction and keep the other (a platformer's run speed
  under gravity).
- Scripts see releases and mouse clicks: `is_key_just_released`,
  `is_mouse_just_pressed` and `is_mouse_just_released`.
- `get_mouse_screen_position()` returns the pointer in the camera frame's
  pixels, the coordinates `draw_text` uses, e.g. for clickable menus.
- `InputHandler::handle_input_with` takes in only the input an
  `InputAccess` allows, `Camera::screen_to_world` inverts `world_to_screen`,
  and `GameRuntime::input` returns the game's input handler.
- Editor: Ctrl+D duplicates the selected entity, Ctrl+C / Ctrl+V copy and
  paste it (through the system clipboard, so also between projects), and
  Delete or Backspace deletes it. The hierarchy's context menus have
  Duplicate, Copy and Paste Entity.
- Editor: dragged entities snap to the grid (hold Shift to move freely), and
  View → Grid sets the grid size and turns snapping off.
- Editor: the inspector's Add Feature menu adds a feature's attributes with
  working values: physics bodies, trigger zones, collision layers, sprite
  effects, sprite sheet animation and more. The engine provides them as
  `attribute_presets()` with `Entity::apply_preset` and `has_preset`.
- Save data: scripts keep values between runs of the game with
  `save_data(key, value)` and `load_data(key)`. Exported games store them in
  the user's data folder, games played in the editor in the project's
  `saves/` folder (ignored by version control in new projects), which
  Project → Clear Save Data empties (`SaveData`,
  `GameRuntime::set_save_data`).
- `ProjectManager::make_entity_paths_relative` and `resolve_entity_paths`
  convert a single entity's paths, and `RenderEngine::set_grid_size` sets
  the editor grid's cell size.

### Changed

- Faster frames, measured with the new `cargo bench --bench frame`: calling
  a script's hooks costs about a quarter of what it did (entity and scene ids
  are passed as cached Lua strings, script files are looked up once per
  frame, and only scripts with collision hooks track contacts), and drawing
  sprites about a fifth (consecutive sprites with the same texture are
  painted as one mesh, texture ids are cached, and looking up a missing
  attribute no longer allocates). `render::paint_sprites` paints a render
  queue that way, and `Entity::attribute` looks attributes up without
  allocating.
- The editor draws the selection outline over every sprite instead of right
  above the selected one.
- `get_mouse_position()` returns the pointer in world coordinates, through
  the camera, instead of window coordinates, which differed between the
  editor and exported games (breaking for scripts that relied on window
  coordinates; `get_mouse_screen_position()` gives camera frame pixels). In
  an exported game whose camera frame starts at (0, 0) and fills the window
  at its own size, the values are unchanged.
- The Star Catcher demo saves its best score between runs.
- `LuaScripting::hud()` returns everything scripts drew over the game this
  frame (`HudItem`s); `hud_texts()` returns copies of the texts among them,
  instead of a borrow of a list of texts (breaking for Rust code that used
  the borrow).
- `Entity` has a `tilemap` field, `RenderQueueEntry` a `quads` field and
  `ColliderOutline` a `one_way` field (breaking for Rust code that
  constructs them).

### Fixed

- A key or mouse button pressed and released between two frames was missed;
  it now counts as just pressed (and just released) in the next frame.
- While playing in the editor, typing in a text field and clicking the play
  buttons or panels reached the game as key presses and clicks.
- `cargo run -p star_catcher` from the repository root, as the demo's
  README says, couldn't find the game's project; games started with
  `cargo run` now also look in their package's folder.

## [0.5.0] - 2026-11-24

Games with several scenes and prefabs, and trigger zones, collision layers
and raycasts for physics.

### Added

- Trigger zones: colliders with `is_sensor = true` report overlaps (through
  `get_colliding_entities` and `on_collision`) without blocking anything.
- Collision layers: `collision_layer` (1 to 32) and `collides_with` (e.g.
  `"1,3"`) decide which colliders interact.
- Raycasts: `PhysicsEngine::raycast`, and `raycast(x1, y1, x2, y2,
  exclude_id)` in scripts, return the first collider a segment hits.
- An `on_collision_end(scene_id, entity_id, other_id)` script hook, called
  when a contact or overlap ends, including when the other entity was
  removed.
- Scene switching: scripts call `change_scene("level 2")` (Rust code:
  `GameRuntime::switch_scene`). The scene starts over as it was when the game
  started; `script_state` and playing sounds carry over.
- Prefabs: `spawn(scene_id, "prefabs/bullet", x, y)` copies an entity, with
  its attributes, images, script and physics body, as it was when the game
  started. A scene that never plays works as a prefab library.
  `find_entity(scene_id, name)` returns an entity's id by name.

### Changed

- `ColliderOutline` has an `is_sensor` field (breaking for Rust code that
  constructs outlines), and collider outlines draw sensors in green.
- The Star Catcher demo starts on a title screen that shows the best score,
  and a game over is a screen of its own: Space plays again, Esc returns to
  the title. Stars and rocks are prefabs in a `prefabs` scene, on a collision
  layer of their own so they no longer bump into each other.

### Fixed

- While playing, the editor's red camera rectangle stayed where the camera
  was before Play. It now follows the game's camera as scripts move it, and
  shows the camera of the scene the game switched to.

## [0.4.0] - 2026-11-24

Text, sprite animation and audio volume for games, and exported games no
longer show debug outlines.

### Added

- Text: `draw_text(text, x, y, {size, color, align})` draws text over the
  game (scores, timers, messages). It is laid out in the camera frame's
  pixels, so it scales with the window like the sprites.
- Sprite sheets and animation. An entity with a `frame_size` shows one frame
  of its image (`frame`); `animation = "0-3"` (with `animation_fps` and
  `animation_loop`) plays frames while the game runs, and scripts call
  `play_animation(scene_id, entity_id, "0-3", {fps, loop, restart})`.
  Physics bodies are one frame big.
- Sprites can be mirrored (`flip_x`, `flip_y`), faded (`opacity`) and tinted
  (`tint = "#rrggbb"`) through attributes, in the editor and in games.
- Audio volume and looping. Scripts call
  `play_sound(path, {volume = 0.5, loop = true})`, `set_sound_volume` and
  `set_master_volume`; Rust code uses `AudioEngine::play_sound_with`,
  `set_volume` and `set_master_volume`.
- `AudioEngine::offline` mixes sounds into a sample stream instead of an audio
  device, so playback can be tested on machines without one.
- `Entity::get_bool`, `get_float`, `get_string`, `get_vector2` and
  `set_or_create_attribute` read and write optional attributes by name.

### Changed

- `render::paint_sprite` takes the texture rectangle and tint color to draw
  with, and `RenderQueueEntry` has `uv` and `tint` fields (breaking for Rust
  code that paints sprites itself).
- The Star Catcher demo shows its score as text instead of a row of small
  stars.

### Fixed

- Exported games drew the physics collider outlines, a debugging aid, over
  the game. They are now off unless enabled (`GameRuntime::set_show_colliders`);
  the editor shows them while playing, and View → Collider Outlines hides them.
- Import Sound and the inspector's audio preview accept FLAC files, which the
  engine could already play.

## [0.3.0] - 2026-11-24

The first release as an open-source project, after a full audit of the code.

### Changed (breaking)

- The repository is a cargo workspace: the engine library
  `rust-2d-game-engine` at the root, the editor `rust-2d-game-editor` in
  `editor/` (the editor binary was called `rust-2d-game-engine` before), and
  the demo in `demo/`. Exported games depend on the engine only.
- Engine modules are renamed: `ecs` → `scene`, `physics_engine` → `physics`,
  `render_engine` → `render`, `lua_scripting` → `scripting`, `game_runtime` →
  `runtime`, `audio_engine` → `audio`, `input_handler` → `input`,
  `project_manager` → `project`.
- A game's `main.rs` is a single call to `rust_2d_game_engine::player::run`.
- Physics bodies are centered on their sprite and rotating bodies write their
  angle to the `rotation` attribute. Colliders default to rectangles (the
  "near-square sprites become circles" rule is gone). `apply_force` acts for
  the frame it is called in, independent of the frame rate.
- `GameRuntime` has explicit `run` / `pause` / `resume` / `reset` / `restart`
  and a headless `tick`; the `Game` trait and `InputContext` are removed.
- Physics API: `(f32, f32)` tuples instead of rapier vectors, ids by value,
  `collider_outlines` instead of `get_collider_data`.
- Scripts run in a sandbox: no `io`, `package`/`require`, `debug`, or
  `os.execute`; `os` keeps its clock functions. A hook call is aborted after 1
  second.
- `keys_pressed` names: mouse buttons are `MouseLeft` / `MouseRight` /
  `MouseMiddle`; `Cmd` is reported only for the macOS Command key.
- `project.epm` no longer stores the project's absolute path. Only
  `project.epm` is required to open a project.
- New attributes added in the inspector keep their name (no `metadata_`
  prefix) and must be identifiers.
- Minimum supported Rust version: 1.95. Rust edition 2024.

### Added

- Star Catcher, an original demo game with generated assets, replacing the
  Flappy Bird demo.
- Exported games scale the scene's camera frame to the window (letterboxed),
  show startup errors, and restart with Enter or R after game over.
- Script bindings: `set_angular_velocity`, `create_attribute_string`,
  `create_attribute_int`, and the `delta_time` global; `print` writes to the
  editor console.
- Hot reload keeps a script's variables; a script with errors keeps its last
  working version running.
- Gravity fields (`creates_gravity`) with a `gravity_strength` attribute.
- Editor: console Clear button, repeat counts for repeated messages, macOS
  Cmd shortcuts, Ctrl+Shift+Z redo, warnings before deleting files entities
  use.
- Projects created by downloaded editor releases depend on the matching engine
  release from GitHub.
- Builds include the engine's LICENSE and NOTICE next to the game.
- CI on Linux, Windows and macOS, plus an MSRV check.

### Fixed

- Click-to-select and drag-to-move in the viewport didn't work in any project
  (scenes were keyed by a different id than their own).
- Entering `inf` or `nan` in the inspector made the project unopenable.
- The inspector panicked on non-ASCII attribute names, and the editor crashed
  when previewing images larger than the GPU texture limit.
- Inspector fields could write stale values back after an undo; each edit was
  recorded twice in the undo history; Set Active wasn't saved.
- Re-opening the open script discarded unsaved edits; opening another project
  left the old game running.
- Lua `remove_entity` left the physics body behind as an invisible obstacle,
  and one removed entity could stop other entities from moving.
- Torque accumulated forever; `set_gravity` carried over into the next Play;
  `set_x` / `set_position` were undone by the physics step for physics
  entities.
- A script could crash the editor through `set_attribute` with a table whose
  metatable called back into the engine; `stop_sound(nil)` raised an error.
- Saves could leave truncated files after a crash (they are now atomic), and
  projects cloned from git failed to open when an asset folder was empty.
- Generated projects failed to build for folder names starting with a digit
  or containing braces or quotes.
- Many smaller issues listed in the commit history.

### Removed

- Unused dependencies `rayon` and `sha2`, and dead code surfaced by the
  workspace split.
- Third-party assets of unclear license (the Flappy Bird demo, test audio).

## [0.2.0] - 2026-08-09

Renovation of the 2024 course project: rewritten Lua scripting core, physics
and runtime fixes, GPU texture caching, undo/redo, viewport picking and
dragging, script editor improvements, CI and multi-platform releases.

[Unreleased]: https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/compare/v0.8.0...HEAD
[0.8.0]: https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/releases/tag/v0.2.0

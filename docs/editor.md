# Editor (`editor/`)

The `rust-2d-game-editor` binary: an eframe application with the menu bar,
the scene hierarchy and file browser (left), the inspector (right), the
console (bottom), and a center area that is either the **viewport** (Viewer
tab) or the **script editor** (Editor tab).

## Modules

| Piece | Module | Role |
|---|---|---|
| App shell | `app/mod.rs` | Layout, shortcuts, cross-panel requests, project switching |
| Viewport | `app/viewport.rs`, `app/gizmos.rs` | Scene view, picking and dragging, the selection's turn and scale handles, editor camera, play controls |
| Script editor | `app/script_editor.rs` | Lua editing, script buffer open/save |
| Console | `app/console.rs` | Log view with level filter, Debug tab (cargo's output when the player is built), Clear |
| Exit | `app/exit.rs` | Close interception and the unsaved-changes prompt |
| Scene hierarchy | `panels/hierarchy/` | Scene/entity tree (an entity's images, sounds and scripts beneath it, then the entities under it; a script opens on click; Ctrl+click selects several), dragging entities under others, create/rename/delete popups, asset attach/detach (an entity runs each of its scripts, in order) |
| File browser | `panels/files.rs` | Project tree (rescanned every 2 s, ⟳ to refresh), new scripts, data files and folders (➕, or a folder's right-click menu; `project/new_file.rs`), file selection/deletion, assets dragged from it (`DraggedAsset`) |
| Inspector | `panels/inspector.rs` | An entity's Visible and Active switches and tags, attributes (edit/add/delete), file previews, snippet insertion |
| Input actions | `panels/input_actions.rs` | The project's input actions and their bindings (Project → Input Actions) |
| Display settings | `panels/display_settings.rs` | The game's window size, resizable, fullscreen, icon and pixel art (Project → Display Settings) |
| Menus | `menu_bar.rs`, `menus/` | File, Edit (undo/redo), View, Import, Project (input actions, display settings, export, clear save data) |
| State | `state.rs` | Shared state: open project, selection (several entities at once), undo history, requests; duplicating, copying and pasting entities |
| Clipboard | `clipboard.rs` | Entities as clipboard text, for pasting between windows and projects |
| Prefabs | `prefabs.rs` | Prefab instances: placing them, keeping them like their templates (`PrefabSync`), unlinking them, reverting what they changed |
| Project operations | `project/` | Scaffolding, asset import, builds (see [project.md](project.md)) |

## How the panels cooperate

Panels never call each other. They change `GuiState` or leave a request in it,
and the app shell handles requests after drawing the frame:

- `open_script_request` — open a script in the editor (files panel,
  hierarchy, inspector's Edit Script button). Opening the file that's already
  open just switches to the Editor tab; switching files saves the current one
  first, and if that fails the current file stays open.
- `script_insert_request` — insert a snippet at the editor cursor (clicking an
  attribute name inserts `get_attribute(scene_id, entity_id, "…")`).
- `save_requested` / `export_requested` — File > Save Project and Project >
  Export Game save the script buffer before saving or exporting.
- **Export Game** (Project menu) has an item per platform, available when
  its player is next to the editor (or, for the editor's own platform, when
  it runs from an engine checkout); the game goes to
  `export/<platform>/<game>/` on a background thread, a dialog showing
  where (see [project.md](project.md#operations)).
- `deleted_file` — closes the script buffer if its file was deleted.
- `project_generation` — opening or creating a project increments it; the
  shell then saves and closes the script buffer, resets the running game,
  clears caches, selection, popups and the inspector.

## Editing, saving and undo

Every completed change (create/rename/delete of scenes and entities, attribute
edits, asset attach/detach, viewport drags, Set Active) goes through
`GuiState::commit_change`: prefab instances are brought up to date with
their templates (see [Prefab instances](#prefab-instances)), the project is
**saved** and an **undo step** is recorded, unless nothing actually changed.
Save failures are reported in the console.

- Undo: Ctrl+Z (Cmd+Z on macOS). Redo: Ctrl+Y or Ctrl+Shift+Z. They apply
  when no text field has focus, or through the Edit menu. The history keeps 50
  states and starts over when a project is opened.
- Inspector fields always show the current value. Text typed into a field is
  applied when the field loses focus (or Enter), when another item is
  selected, and only if it parses as the attribute's type and differs from the
  current value. Infinite and NaN numbers are rejected.
- New attributes need a name made of ASCII letters, digits and underscores
  that doesn't start with a digit, so it can be used from scripts as is.
- Under an entity's name, **Visible** and **Active** switch whether it's
  drawn and whether it takes part in the game, and **Tags** lists its tags
  separated by commas (applied like a field: each trimmed, each once; an
  invalid one is refused with the reason shown, the field kept to fix).
- Deleting a scene, entity or file asks for confirmation; deleting a file that
  entities still use lists them, and deleting an entity says how many
  entities under it go too.
- **Assets** dragged from the file browser onto an entity of the hierarchy
  are attached to it (`GuiState::attach_asset`: an image, its sprite if it
  had none; a sound; a script it then runs; an atlas, which it then shows:
  `project::use_atlas`), and an image dropped on a
  scene becomes a sprite in the middle of its camera frame
  (`GuiState::add_sprite`); one undo step each. Drop targets take only the
  payload they want (`panels::dropped`), so an entity and an asset can
  share them.
- **Parents and children**: in the hierarchy, an entity dragged onto another
  of its scene goes under it, and dropped on its scene becomes top-level,
  where it is in the world either way (`Scene::set_parent`; one undo step;
  what can't be, like an entity under itself, is reported in the console).
  Entities are listed under their parent, each level by name; a search lists
  the entities found without nesting. An entity's menu has **Add Child
  Entity…** (the create popup, for an entity made under it at its place)
  and, for a child, **Make Top-Level**. The inspector shows a child's parent
  under its name (**Under** *name*, a link that selects it). See
  [scene.md](scene.md#parents-and-children).
- **Selecting several entities**: Ctrl+click (Cmd+click) in the hierarchy
  or the viewport adds an entity to the selection or takes it out of it,
  and a box dragged in the viewport selects what it touches. The selection
  (`GuiState::selected_entities`) is of one scene; the inspector shows the
  last one selected (`toggle_entity`, `select_entities`). What's done to
  the selection is done to the selected entities that aren't under another
  selected one (`GuiState::selection_roots`), each with everything under
  it. Dragged in the hierarchy, a selected entity takes the others along
  (`GuiState::reparent_entities`).
- **Entities**: Ctrl+D duplicates the selected entities, Ctrl+C / Ctrl+V copy
  them to the system clipboard and paste them into the selected scene (or
  the active one), and Delete or Backspace deletes them after confirmation
  (which says how many), each with everything under it. An entity's context
  menu has Duplicate, Copy and Delete, for the selection when the entity is
  part of it; the scene's has Paste Entity (what was last copied in this
  editor). A copy keeps the name, attributes and assets and gets a new id; a
  duplicate goes under the same parent, a paste is top-level, where the
  entity copied was in the world (`Scene::detached_subtree_entities`). When
  a copy would be where an entity of the same name is in the world, it
  moves 16 px right and down, so repeated duplicates cascade. The clipboard
  holds JSON with project-relative paths (see [project.md](project.md)), so
  entities can be pasted into another project that has the same assets. The
  shortcuts apply when no text field has focus and the game isn't playing.
- **Tilemaps**: Create → Tilemap adds an entity with an empty tilemap of
  32 px tiles and `has_collision` (a solid ground; turn it off for
  decoration). Its inspector section picks the tileset among the project's
  images, sets the tile size, counts the tiles, and has a palette of the
  tileset's tiles (the first 512), laid out in the tileset's columns
  (scrolling sideways when they don't fit), plus an Eraser. Clicking a tile
  makes it the brush; dragging across tiles makes the rectangle they span a
  **stamp**, painted as the tiles are laid out in the tileset (a tree, a
  house). The brush's tiles are outlined in yellow. Below the palette, a
  single tile is set to collide as solid, as a one-way platform, not at all
  (passable) or as a slope (45° or gentle, rising to the right or the left;
  a gentle one is a lower and an upper half, side by side), and animated:
  its frames typed like a sprite animation's (`5,9` or `5-8`, applied with
  Enter, emptied to stop) and their speed. In the palette, one-way tiles
  have a cyan top edge, passable ones a dashed border, slopes their line in
  blue, animated ones an orange triangle and a terrain's tiles a dot of its
  color (hollow for tiles joining it); the selected tilemap plays its
  animations in the viewport.
- **Terrains** (auto-tiling): under the palette, ➕ Terrain adds a terrain to
  the tilemap and makes it the brush, with its tiles being edited: the
  palette's tiles grow, and clicking a tile's middle third puts it in the
  terrain, then makes it join the terrain (outlined: counted as the
  terrain, never painted, like a slope), then takes it out; its edges and
  corners mark the neighbors it connects to (the ground goes on into them),
  shown in the terrain's color. Other terrains' tiles are dimmed (clicking
  one moves it to this terrain).
  Edit tiles turns the editing on and off. Each terrain is listed with its
  color, to choose as the brush, ✏ rename (applied with Enter) and 🗑
  remove (its cells keep their tiles); Terrain eraser empties cells and
  fits the terrain tiles around them again. Painting with a terrain gives
  each cell the terrain's tile that best fits the cells around it holding
  the terrain, and fits theirs again (`Tilemap::paint_terrain`, see
  [scene.md](scene.md#terrains)); painting tiles, stamps or with the Eraser
  changes the cells painted only, so tiles put by hand stay.
- **Painting**: once the tilemap has a tileset (tiles painted without one
  would be invisible, yet solid), 🖊 Paint turns on paint mode for the
  selected tilemap, with the brush (a tile, a stamp, a terrain or an
  eraser) and a tool, picked in the inspector or with a key: **Brush** (B)
  paints the cells the pointer drags across, filling the cells between two
  frames' positions (a stamp goes down whole, its copies side by side from
  the first); **Line** (L) paints the cells on the straight line dragged
  from one end to the other once the button is released, outlined
  meanwhile; **Rectangle** (R) fills the rectangle dragged from one corner
  to the other once the button is released, outlined meanwhile (a stamp
  repeated from the corner where the drag began); **Fill** (F) fills the
  cell clicked and every cell connected to it holding the same, within the
  tiles' bounds (`Tilemap::flood_fill`; a stamp repeated from the cell
  clicked; with a terrain, the cells holding the same terrain, whatever
  their tiles). Each stroke, line, rectangle or fill is one undo step. The
  cell under the pointer (or the stamp put there) is outlined, the tool is
  named under the paint hint, selecting and dragging entities is off (a
  drag that began before, like the one that selected the tilemap, still
  moves it), right-drag still pans, and Esc ends paint mode. See
  [scene.md](scene.md#tilemaps).
- **Atlases** (see [render.md](render.md#texture-atlases)): Import →
  Import Atlas (or a `.json` dragged onto the window) copies a packer's
  JSON into `assets/images/` with the image it names, which must be beside
  it. The inspector of an entity with an `atlas` attribute (the Atlas
  sprite preset) has an Atlas section: the atlas file, chosen among the
  project's JSON files that read as atlases (it becomes the entity's
  `atlas`, and its image the entity's first image), its frames as
  thumbnails, the one shown outlined, a click on another showing it (by
  `frame_name` when the entity names its frames, else by number), and its
  tags, a click on one making it the entity's `animation` (again, none).
- **Particles**: an emitter (see [render.md](render.md#particles)) shows as
  an orange ring in the viewport, where it can be clicked and dragged; while
  it's selected, it previews its particles, and the viewport keeps
  redrawing as long as particles are alive.
- **Presets**: the inspector's Add Feature menu adds the attributes an engine
  feature needs, with working values: physics (physics, static or kinematic
  body, trigger zone, collision layers, collider size, circle and rounded
  colliders, gravity scale, gravity field, and joints: hinge, slider, rope,
  spring, weld and a joint motor), sprites (scale, rotation, mirror,
  opacity, tint, blend mode, parallax, repeat), animation (sprite sheet, atlas sprite,
  animation), UI (panel, label, button, image, bar), effects
  (particles, light, shadow caster, shader) and, for the camera, lighting and
  post-processing (ambient light, bloom, color grading, pixelate, vignette,
  post shader). Attributes the entity has keep their values; presets it has
  entirely are greyed out (see [scene.md](scene.md)).
- **Effects in the viewport**: the scene view draws with the GPU renderer
  as the game does (blend modes, shaders, lights, post-processing; see
  [render.md](render.md#effects-and-the-gpu-renderer)), its shaders' time
  the editor's clock.
- **Joints**: the viewport draws every entity's joint where it goes when
  the game plays (`physics::planned_joint`), in magenta: a hinge or a
  slider as a ring around its point, a weld as a square, a rope as a line
  to its other end and a spring as a dashed one, with a dotted line to the
  middle of the entity it's joined to (see
  [physics.md](physics.md#joints)).

Edits made while the game is playing change the editor's scenes, not the
running game (Play gives the game its own copy). Undo works while playing.

What the game saves with `save_data` while playing in the editor goes to the
project's `saves/save.json`, not where the exported game keeps its saves (see
[save.md](save.md)). Project → Clear Save Data deletes it.

Project → Input Actions opens the project's input actions (see
[input.md](input.md#input-actions)): each action with its bindings, which
go with a click, and a **+ Add** menu: **Press a key…** binds the next key
pressed (which the editor's shortcuts then don't see: Delete binds Delete
rather than deleting the selected entity), and submenus offer the mouse
buttons, gamepad buttons and stick and trigger directions, for any gamepad
or, chosen at the top of the window, one of the first four (local
multiplayer). Actions are added (scrolled into view), renamed (✏) and
removed (🗑); an action with a stick or trigger has a threshold, how far
it's pushed to press the action. Changes are saved to `project.epm` at once
(a dragged threshold when the drag ends) and reach the game the next time
it plays. A build that reads no gamepads (on Linux, one without the
`gamepads` feature, see [input.md](input.md#gamepads)) says so at the top
of the window; gamepad bindings can still be added.

Project → Display Settings… edits the game's display settings (see
[project.md](project.md#layout)): the size its window opens at (the camera
frame's, or one given), whether it's resizable or opens fullscreen, its
icon (one of the project's images) and pixel art. Changes are saved to
`project.epm` at once (a dragged size when the drag ends) and apply to
builds. The editor draws images as the game will: with pixel art,
unsmoothed, in the viewport and while playing.

Project → Global Scripts… (`panels/global_scripts.rs`) lists the
project's global scripts, which run for the whole game, in every scene (see
[scripting.md](scripting.md#global-scripts)): **+ Add** offers the
project's other Lua scripts (outside `export` and `saves`), ⏶ and ⏷ move
one before or after the next (their hooks run in this order), and 🗑
removes one. Changes are saved to `project.epm` at once and reach the game
the next time it plays.

## Prefab instances

Any entity can be a **template** (a prefab), often one designed in a scene
that never plays, like "prefabs". Copied (its menu, or Ctrl+C), it's pasted
into a scene as an **instance** with the scene's Paste as Instance: a copy of
it and everything under it, where it is in the world, which follows it
(`prefabs::instance_of`, `GuiState::paste_instances`). Each entity of the
instance is linked to the template entity it copies (`Entity::prefab`, a
`PrefabLink`).

Whenever the scenes change (`commit_change`), `PrefabSync::sync` brings the
instances up to date: each attribute and property (`name`, `images`,
`sounds`, `scripts`, `tags`, `tilemap`, `visible`, `active`) of an entity
of an instance takes its template's, except those it overrides. What an
instance changes itself becomes an override: the sync compares it with the
template as it was at the last sync (kept in memory, and taken again when a
project is opened and on undo and redo, when the instances are up to date),
so moving an instance in the viewport, painting its tilemap or typing in
the inspector all count. An instance's root keeps its own `x`, `y` and
`position` from the start. Entities added under a template come to its
instances, under the copies of their parents; those taken away go (with
what's under them); entities put under an instance by hand stay its own,
and so do instances placed inside it. An instance of an instance follows
it, and through it its template, a round of the sync later (at most 8).

The hierarchy marks instances' roots with 🔗. The inspector says what an
entity is an instance of (or part of), with **Select Template** and, on the
root, **Unlink** (ordinary entities from then on, one undo step), and lists
what it changed, each with ↺ to follow the template again (it takes the
template's at once). An instance whose template was deleted stays as it is,
the inspector saying so. Instances are whole copies in the scene files, so
the game, `spawn` and exported games see ordinary entities.

## Viewport (Viewer tab)

- **UI elements** (see [render.md](render.md#ui-elements)) are drawn in the
  game's camera frame (the red rectangle), over the scene, as the game
  draws them. A click selects one (they're over the sprites); a drag moves
  it in the frame (its `x` / `y`, from its UI parent's corner, on the grid
  unless Shift is held); the square at the selected one's bottom-right
  corner sizes it (`ui_size`). The inspector's Add Feature → UI makes an
  entity a panel, a label, a button, an image or a bar.
- **Left-click**: select the topmost entity under the cursor (a gold
  outline, turned with it); click empty space to deselect. Ctrl+click
  (Cmd+click) adds the entity to the selection, or takes it out of it.
  Hidden and inactive entities show faded (`RenderEngine::set_show_hidden`),
  and can be picked; their names are faded in the hierarchy too.
- **Left-drag** on an entity: move it, with the other selected entities
  if it's one of them (an entity that isn't is selected first, alone, or
  with Ctrl among the others); one undo step. Children move where they are
  in the world, their own `x` / `y` set to match; a selected entity under
  another selected one moves with it. The entity grabbed snaps to the grid
  (View → Grid → Snap to Grid), the others keep their places relative to
  it; holding Shift inverts snapping.
- **Left-drag** on empty space: a box that selects the entities it touches
  when let go (with Ctrl, besides those selected). Clicks and boxes find a
  turned sprite where it's drawn, turned.
- **Dropping assets**: an image dragged from the file browser and dropped
  on the viewport becomes a sprite entity named after the file, centered
  where it's dropped (its corner on the grid when snapping); a sound or a
  script dropped on an entity is attached to it, which is outlined while
  one is held over it. Files dragged from the system onto the window are
  imported into the project's assets folder of their kind first (files of
  the project are used where they are; a name the project has already is
  refused), then handled the same when dropped on the viewport.
- **Handles** of a sprite selected alone (`app/gizmos.rs`): the round one
  above it turns it around its middle (its `rotation`; a child's relative
  to its parent), by steps of 15° with Shift; the square one at its
  bottom-right corner scales it around its middle (its `scale`, created if
  missing), each side by how much farther the pointer is from the middle
  along it, or with Shift keeping its proportions, never below 0.01. One
  undo step each. Tilemaps and particle emitters have no handles.
- **Right-drag / Alt+drag**: pan. **Scroll**: zoom towards the cursor.
- Camera input only applies while the pointer is over the viewport itself,
  not over a window floating above it.
- The grid is world-locked. Its cell size is set in View → Grid (8 to 128
  px, 32 by default); while zoomed out, lines are drawn every 2, 4, …
  cells. The red rectangle is the frame of the scene's default camera.

While playing, the viewport shows the game through the editor's camera, with
collider outlines drawn over it (View → Collider Outlines turns them off).
The game gets the keyboard unless an editor text field has focus (clicking the
game takes it back), and mouse clicks and scrolling only over the game itself,
not over panels or the play buttons. The red rectangle then shows what the
exported game frames: the camera of the scene the game is in, where the game's
scripts moved it. Paused and Ended keep the last frame. The game only advances
while the Viewer tab is shown.

## Animation window

View → Panels → Animation opens a window showing the selected entity's
keyframe clip (its `clip` attribute's file; see [animation.md](animation.md))
on a timeline (`panels/timeline.rs`):

- **New Clip**, for an entity without one, makes
  `assets/animations/<name>.anim` (looping, a second long) and sets the
  entity's `clip` to it.
- The header plays the clip in the viewport (▶/⏸), takes it back to the
  start, and sets the playhead's time, the clip's length and whether it
  loops.
- Each **track** is a row: its target and attribute, **Key** (key the
  attribute's current value at the playhead, replacing a key there), ✖
  (remove the track), and its keys as diamonds. **Add Track** takes a
  target (the entity, or a child by its path of names) and one of its
  attributes, keyed at once. The way to animate: move the playhead, change
  the attribute (in the inspector or the viewport), press Key.
- Clicking the ruler (or dragging on it) moves the playhead; clicking a key
  or an event selects it, dragging moves it (in steps of 0.01 s). The
  selected key's time and ease (`step`, `linear`, `quad_in`, ...) can be
  changed, and it can be deleted; so can an event's name and time.
  **Add Event** puts a named event at the playhead.
- While the window is open on an entity with a clip, the viewport shows the
  entity (and the children its tracks move) as the clip has them at the
  playhead, on a copy of the scene: the scene keeps its own values.
- Every change is saved to the clip's file at once; a game playing it
  reads it again (see [animation.md](animation.md#playing-clips)).

## Animator window

View → Panels → Animator opens a window showing the selected entity's state
machine (its `animator` attribute's file; see
[animation.md](animation.md#state-machines)) as a graph
(`panels/animator.rs`):

- **New Animator**, for an entity without one, makes
  `assets/animations/<name>.animator`, with a state `idle` playing the
  entity's clip, and sets the entity's `animator` to it.
- States are boxes, placed around an ellipse until they're dragged (where
  they are is saved in the file); the start state's is outlined in green,
  the selected one's in the selection's color. Dragging the background
  moves the graph.
  Transitions are arrows from state to state, each bending to its left, so
  two ways between the same states go apart; those from any state start
  at an **Any State** box. Hovering over an arrow says what it waits for.
- A click on a box selects the state: its name (renaming it renames it in
  the transitions too), its clip (the project's `.anim` files), its speed
  and whether it loops (as the clip says, yes or no); **Start Here** makes
  it the start state, **Delete State** removes it with its transitions, and
  **Edit Clip** sets the entity's `clip` to the state's and opens the
  Animation window on it.
- A click on an arrow selects the transition: where it goes from (a state
  or any state) and to, its blend, whether it waits for the clip's end and
  whether it consumes its triggers, its place among the transitions (tried
  in order: ⏶ ⏷), and its conditions, typed one a line, each checked as
  it's typed (they're saved once every line reads).
- **Add State** adds a state playing no clip; **Add Transition** one from
  the selected state (or the first) to the next state.
- Every change is saved to the file at once, once the animator checks out
  (a state named like another, say, is shown instead). While the game
  plays, the window says which state the entity is in, and its box is
  lit.

## New files

The file browser makes new files and folders (`project::create_new`):
➕ in its header offers New Script…, New Data File… and New Folder…, in
`assets/scripts`, `assets/data` and `assets`; a folder's right-click menu
offers them in that folder. A window asks for the name: the extension
(`.lua`, `.json`) is added unless given, and a name with a path separator
or a character a system refuses, or one taken already, is refused there
without writing anything (Enter makes it, Esc cancels). Missing folders
are made. A script starts from a template with `init` and `update`, a data
file as an empty JSON object; either is then selected and opened in the
script editor.

## Script editor (Editor tab)

- Lua syntax highlighting, line numbers, Ln/Col, live syntax checking.
- Data files (`load_json`, `load_text`) open from the file browser too
  (`TextKind`): `.json` highlighted and checked as JSON, `.txt` and `.csv`
  as plain text, without breakpoints or a template.
- Engine API palette (📖 API): every binding with its signature and doc; click
  to insert at the cursor.
- Empty files offer a template with `init`, `update`, `on_collision` and
  `on_collision_end`.
- Saving: Ctrl+S (Cmd+S), focus loss, switching files or tabs, Play, Save
  Project, Export Game. Unsaved changes show a ⏺ marker.
- Breakpoints: a click on a line's number (or F9 on the cursor's line) sets
  or removes one, a red dot (`GuiState::breakpoints`); the game is given
  them as they change (see [Debugger window](#debugger-window)).

## Debugger window

View → Panels → Debugger (`panels/debugger.rs`), for the game playing in
the editor:

- **Profiler**: the last frame's CPU time and the average of the last 60,
  part by part (scripts, fixed scripts, physics, animation, the rest of
  the tick, painting) as bars against a 60 fps frame, and a graph of the
  last 240 frames' times with the 1/60 s line. **Time each script file**
  lists the last frame's time in each script file, the slowest first
  (scripts are timed only while it's on and the profiler shows).
- **Entities**: the running game's active scene as it is, found by name;
  the selected entity's attributes, live and editable (numbers dragged,
  booleans checked, text typed): the game changes at once.
- **Breakpoints**: those set, each opening its line, removable. When the
  game pauses at one, the window opens on this tab: where it paused, the
  calls that led there (each opening its line), **Resume** (to the next
  breakpoint reached) and **Step Frame**.

## Exit

Scene edits are saved as they happen, so exiting only asks for confirmation
when the script editor has unsaved changes (Save & Exit / Discard & Exit /
Cancel). If saving fails, the editor stays open. The prompt also appears when
the window is closed while minimized.

## Testing

`app/mod.rs` has headless tests that run the whole editor UI through
`egui::Context::run_ui` with a real project, catching panics in panels without
a window. Its `screenshots` test, run by hand (`SCREENSHOT_DIR=<dir> cargo
test -p rust-2d-game-editor screenshots -- --ignored`), draws the editor
through egui-wgpu on whatever GPU wgpu finds (`render::offscreen`; a
software one does) and saves the scene view, the Animation window, the
game playing with the Debugger, and the script editor there as PNG files.

## Known limitations

- The Debugger shows the CPU's side of frames, not the GPU's; it shows
  the game's active scene only, and up to 500 entities of it.
- UI elements are placed one at a time (a box selection leaves them out,
  and a drag moves only the one grabbed); hidden ones aren't shown in the
  viewport (the hierarchy selects them).
- The Animator window edits the state machine of the selected entity,
  without undo; its graph's arrows are curves that can pass behind other
  boxes, and a transition can't be drawn by dragging from state to state.
- The Animation window edits one clip, the selected entity's, without
  undo (each change is saved to its file at once), copying keys or
  selecting several; its keys move by dragging one at a time.
- Several selected entities move, are duplicated, copied and deleted
  together, but the inspector edits only one at a time, and only a sprite
  selected alone has turn and scale handles. The hierarchy has no
  Shift+click range selection.
- Stamps are rectangles of the tileset: tiles can't be picked up from the
  map, turned or mirrored. Terrains match tiles to their eight neighbors
  only (no transitions from one terrain to another), and among tiles that
  fit as well a new cell gets the lowest numbered (no random variations).
- Prefab instances follow their template when a change is committed (a
  drag of the template, once it's dropped), not while it's being made. An
  override covers a whole attribute or property (all of an instance's
  images, not one). A template's children come to its instances at the end
  of the instance's own; the order of children isn't kept in step.
  Instances can't be placed by dragging a template into the viewport.
  Pasted into another project, an instance's template is gone there.
- Grid settings (snapping, size) aren't saved: every session starts with
  snapping on and 32 px cells.
- `rfd` file dialogs block the UI while open.
- The file browser makes scripts, data files and folders, but doesn't
  rename or move files (scenes' paths to them would break), and only
  deletes files, not folders.
- The editor and the runtime each own a `RenderEngine`, so images are decoded
  and uploaded twice.
- The file tree is rescanned on the UI thread every 2 seconds.
- Input action changes aren't part of undo, and a key can't be bound with
  modifiers (Ctrl+S).

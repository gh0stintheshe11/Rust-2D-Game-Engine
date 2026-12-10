# Lua Scripting (`src/scripting/`)

Game logic is written in Lua 5.4 files attached to entities
(`entity.scripts`). While the game plays, the engine calls each script's
hooks for its entity: an entity can run several scripts, each as an
**instance** with its own `self` (see [Instances and `self`](#instances-and-self)).

## Sessions

A **session** spans one Play (from ▶ until Stop/Reset/restart), including
scene changes (see [Scenes and prefabs](#scenes-and-prefabs)).
`GameRuntime::run` calls `start_session(scene_manager, physics, input, audio)`,
which creates a fresh sandboxed VM, resets the globals, registers all engine
bindings, and keeps a copy of the scenes for `spawn` to copy templates from.
Bindings hold `Rc<RefCell<…>>` handles to the runtime's subsystems (no
`unsafe`, no raw pointers), and never call back into Lua while holding a
borrow.

Every rendered frame the runtime calls `update_global_time(dt)`,
`bind_keys_pressed(&input)` and `run_scripts_for_scene(scene_id)`; after
every physics step it calls `dispatch_collision_events(scene_id)`.

Every call into scripts goes through one `Runner` (`instances.rs`), which the
engine and the bindings that call scripts (`send`, `remove_entity`'s
`on_destroy`, timers) share: it keeps the loaded files and the instances,
binds `self`, and applies the time limit.

## Hooks

| Hook | When |
|---|---|
| `init(scene_id, entity_id)` | Once per instance (an entity's script) and visit of its scene, before any other hook of that instance (spawned entities get it on their first frame, or when `send` reaches them first) |
| `update(scene_id, entity_id)` | Every rendered frame |
| `fixed_update(scene_id, entity_id)` | Before every physics step: at the physics' fixed rate (60 a second of game time), so zero to a few times a frame; `delta_time` is the step meanwhile. For physics code that must not depend on the frame rate. Read input in `update` (an action just pressed in a frame without a step would be missed here) |
| `on_collision(scene_id, entity_id, other_id)` | When a contact with another physics entity **begins**, or an overlap with a sensor (checked after every physics step; skipped if either entity was removed meanwhile) |
| `on_collision_end(scene_id, entity_id, other_id)` | When such a contact **ends**: the entities separated, or the other one was removed (`get_entity_name` then returns nil). An entity's ended contacts are reported before its new ones |
| `on_click(scene_id, entity_id)` | When the entity, a button UI element (see [render.md](render.md#ui-elements)), is clicked, or pressed with Enter or gamepad A while it has the focus: after the frame's `update`s |
| `on_animation_event(scene_id, entity_id, event, clip)` | When the clip the entity plays reaches one of its events, or `"finished"`, the end of a clip that doesn't loop (after physics, every frame; see [animation.md](animation.md#playing-clips)); `clip` is the entity's `clip` attribute |
| `on_destroy(scene_id, entity_id)` | When a script removes the entity with `remove_entity`, **before** it goes, so the hook still reads it (where it was, for an explosion). It runs inside the `remove_entity` call; removing the entity again from it doesn't run it again, and an error in it is logged without stopping the removal. Not called when the scene changes or the game stops |
| `on_scene_start(scene_id)` | A global script's (see [Global scripts](#global-scripts)): when a scene starts, before its scripts do |

All hooks are optional. An entity with several scripts runs each hook in
each of them that has it, in the order of its scripts; a collision is
reported to all of them before the next one. If `init` raises an error, the
other hooks of that instance are skipped until its script file changes.

## Instances and `self`

An entity runs each of its scripts as an **instance**: the file's code and
its top-level variables (`local count = 0` outside the functions) are shared
by every entity running the file, but each instance has its own **`self`**
table, for the entity's own variables:

```lua
local spawned = 0 -- every enemy running this file shares it

function init(scene_id, entity_id)
    self.hp = 3 -- this enemy's own
    spawned = spawned + 1
end

-- Called by other scripts: send(enemy_id, "hit", 1)
function hit(damage)
    self.hp = self.hp - damage
    if self.hp <= 0 then
        remove_entity(self.scene_id, self.entity_id)
    end
end
```

- `self` is the running instance's in every function of the file, its hooks
  and the helpers they call, and in the callbacks of the timers and tweens it
  made. It starts out holding `self.entity_id` and `self.scene_id`;
  assigning it a new table (`self = {hp = 3}` in `init`) makes that the
  instance's `self`. At a file's top level, and wherever no instance of the
  file runs, `self` is `false`.
- Instances live as long as their entity in the scene (a scene change starts
  them over, like `init`) and survive hot reloads. Files that never mention
  `self` don't get one, at no cost.
- Several scripts make up an entity's behavior together: `health.lua` on the
  player and on every enemy, beside each one's own. Their instances share
  the entity's attributes, but not `self`; they call each other with `send`.

`send(entity_id, name, ...)` calls the function `name` that a script of an
entity of the playing scene defines, as that script's instance (with its
`self`), with the arguments, and returns what it returns:

- With several scripts defining it, the first in the entity's order runs.
  With none, nothing happens and `send` returns nothing, so senders needn't
  know who listens (`send(other_id, "hit", 1)` in `on_collision`, hitting a
  wall or an enemy).
- An entity that isn't in the playing scene is an error, and so is an error
  in the function (it reaches the sender, like any error in a call).
- An instance whose `init` hasn't run (an entity spawned this frame) runs it
  first, so `local id = spawn(scene_id, "bullet", x, y)` then
  `send(id, "launch", 300)` works; a script no entity has run yet is loaded
  then.
- Instead of an entity's id, a global script's name (its file's, without
  `.lua`) calls that global script's function: `send("game", "add_score",
  10)` (see [Global scripts](#global-scripts)). A name that's neither is an
  error.

## Script files and hot reload

- Each script file runs in its **own environment table** whose `__index`
  falls back to the VM globals: scripts see every binding, while their
  top-level definitions (like `update`) don't collide with other scripts.
  All entities running the same file share its environment (its top-level
  variables); each has its own `self` there (see above). The engine sets
  `self` in the environment while an instance runs, and back afterwards,
  from Lua: a file that uses `self` gets small functions that bind it around
  a call (`INSTANCE_CALLS` in `instances.rs`), as mlua guards every table
  write from Rust with a protected call while the VM has a memory limit. A
  call into such a file costs about 90 ns more than into one without `self`.
- Files are compiled once per session. Each frame the engine checks whether a
  file, or a module it required (see [Modules and data
  files](#modules-and-data-files)), changed on disk; if so it is **reloaded
  while the game keeps running**: the previous version's variables are
  carried over (functions are replaced), then the file's top-level code runs
  again; `init` doesn't run again, and instances keep their `self`.
- A file that fails to compile or run is reported once per change. If an
  earlier version worked, it keeps running until the file is fixed.
- A file's code is named after the file (`@path`, Lua's mark of a file
  name), so errors say where as `path:line:`, a long path shortened from
  its start; breakpoints and stacks get the path back (`chunk_file`).
- The entity list is snapshotted before scripts run, so scripts can add and
  remove entities mid-frame.

## Modules and data files

Code several scripts use goes in a **module**: a Lua file in the project's
`assets/scripts` folder (`MODULE_FOLDER`) that `require` runs.

```lua
-- assets/scripts/util.lua
local util = {}
function util.clamp(value, low, high)
    return math.max(low, math.min(high, value))
end
return util
```

```lua
-- any script
local util = require("util")
local items = load_json("assets/data/items.json")

function update(scene_id, entity_id)
    local speed = util.clamp(items.boots.speed, 0, 400)
end
```

- `require(name)` runs `assets/scripts/<name>.lua`, else
  `assets/scripts/<name>/init.lua`: dots or slashes separate folders
  (`"enemies.ai"` is `assets/scripts/enemies/ai.lua`), and a trailing `.lua`
  is allowed. A name with an empty part (`..`, a leading `/`) is an error,
  and so is a file a link takes out of the folder.
- A module runs once per session, the first time it's required, in an
  environment of its own like a script's (it sees every binding; its
  top-level variables don't reach other files), without `self`: pass what
  its functions need. Every `require` of it gets the same value: what the
  file returns, or, when that's nothing, its environment (its top-level
  functions and variables). It runs inside the call that required it,
  sharing its time limit. `Runner::require` (`instances.rs`) keeps the
  modules.
- Modules requiring each other while they load is an error naming the loop
  (`a.lua -> b.lua -> a.lua`). A module that fails isn't kept: the next
  `require` runs it again.
- Hot reload: the engine checks the modules required so far once a frame
  (`refresh_modules`), before the scripts. The files that required a
  changed module while loading, directly or through other modules, load
  again as if they'd changed (each load notes the modules it required and
  when they were modified), and their `require` runs the module again. A
  module that breaks leaves them running as they were, reported once,
  until it's fixed.

A game's data (item tables, levels, dialogue) goes in files under the
project's `assets` folder (`DATA_FILE_FOLDER`), which exports copy:

- `load_json(path)` reads a JSON file into Lua values: objects become
  tables with string keys, arrays lists (from 1), numbers integers or
  floats as written, `null` nil (a hole in a list).
- `load_text(path)` reads a file as a string (CSV, dialogue).
- Paths are project-relative and start with `assets/`
  (`"assets/data/items.json"`), with `/` between folders. Files elsewhere
  (`project.epm`, `scenes/`, outside the project), or that a link takes
  out of `assets`, can't be read. A leading byte order mark is dropped.
- Both read the file at every call: read it once (in `init`, or at a
  module's top level) and keep what it gives. A missing file or invalid
  JSON is an error naming the file (and the line).

## Sandbox and limits

- Available libraries: `string`, `table`, `math`, `utf8`, `coroutine`, and
  `os.clock` / `os.time` / `os.date` / `os.difftime`. There is no `io`,
  `package`, `debug`, `dofile` or `loadfile`; `load` accepts text only.
  `require` is the engine's own, for the project's modules, and
  `load_json` / `load_text` read its data files (see [Modules and data
  files](#modules-and-data-files)).
- `print(...)` writes to the editor console.
- A single hook call (or a file's top-level code) is aborted after **1 second**
  (catches infinite loops, also inside coroutines), and a session's scripts may
  allocate at most **256 MiB**.

The sandbox keeps mistakes from damaging the editor or the machine; it is not
a guarantee against deliberately malicious code. Only open projects you trust.

## Breakpoints and profiling

`set_breakpoints(&[(file, line)])` makes scripts stop at lines of their
files (1 the first). Lua can't wait in the middle of a call, so the
scripts run on: the first breakpoint a frame's scripts reach is kept, with
the calls that led there (`BreakpointHit`: the file, the line, and the
stack, innermost first, each `StackFrame` with the function's name when
Lua knows it from the call, its file, its line and the line its
definition starts at), and the runtime pauses after the frame (see
[runtime.md](runtime.md#debugging)). `take_breakpoint_hit()` gives it.
Breakpoints are checked by the hook that keeps the time limit: with any
set, it runs on every line (`HookTriggers::every_line`), which slows
scripts down; without, only every few thousand instructions, as before.
They're kept across games and checked against the path a script was
loaded from.

`set_script_profiling(true)` times the calls into each script file
(`take_script_times()`: the time and the number of calls since the last
take, the slowest first): only outermost calls are timed, so what a
script's `send` runs in another counts in the caller's time. Off, it costs
one check per call.

## Globals

| Global | Meaning |
|---|---|
| `accumulated_time` | Game seconds since the session started (paused time and the Editor tab excluded) |
| `delta_time` | Game seconds since the previous frame (scaled by the time scale: 0 while paused); in `fixed_update`, the physics step |
| `real_delta_time` | Real seconds since the previous frame, whatever the time scale: for a pause menu's animations |
| `script_state` | Persistent table shared by all scripts; convention: `script_state.state.<key>`. Reset on each Play |
| `keys_pressed` | Sorted array of everything held this frame: `"Ctrl"`, `"Shift"`, `"Alt"`, `"Cmd"` (macOS), key names (`"Space"`, `"A"`, `"ArrowLeft"`, `"ShiftLeft"`, …), `"MouseLeft"` / `"MouseRight"` / `"MouseMiddle"` |

## Bindings

All ids are UUID strings. Paths are relative to the project root.

Physics:

| Function | Notes |
|---|---|
| `set_velocity(entity_id, x, y)` | Entity must have a physics body; a character moves at it (see below) |
| `get_velocity(entity_id)` | `vx, vy` of the entity's physics body, px/s (+y is down): e.g. to set the horizontal speed and keep the vertical one |
| `drop_through_platforms(entity_id)` | The body falls through the one-way tiles it stands on (see [physics.md](physics.md#tilemaps)), until it's clear of them, and it returns `true`; touching none (on solid ground), nothing happens and it returns `false`. A platformer calls it when down is pressed |
| `is_on_floor(entity_id)` | Whether a character (`is_character`, see [physics.md](physics.md#characters)) stood on the ground in the last physics step; `false` for other entities |
| `is_on_wall(entity_id)` / `is_on_ceiling(entity_id)` | Whether a character ran into a wall (or a slope too steep to walk up), or bumped its head, in the last physics step |
| `get_floor(entity_id)` / `get_wall(entity_id)` | `{id, normal_x, normal_y}`: what a character stands on or ran into, and its surface's normal there, pointing out of it (`normal_x > 0`: a wall on its left); nil if nothing |
| `apply_force(entity_id, x, y)` | Pushes for the current frame; call it every frame for a continuous force (independent of the frame rate) |
| `apply_impulse(entity_id, x, y)` | Instant change of momentum |
| `set_angular_velocity(entity_id, radians_per_second)` | Positive spins clockwise on screen; the body needs `can_rotate` |
| `add_entity_to_physics_engine(entity_id)` | Builds the body from the entity's attributes (active scene); re-adding replaces it, e.g. after changing physics attributes |
| `remove_entity_from_physics_engine(entity_id)` | |
| `get_colliding_entities(entity_id)` | Array of entity ids currently touching, or overlapping when either is a sensor; empty if the entity has no body |
| `raycast(x1, y1, x2, y2 [, exclude_id])` | `{id, x, y, distance, normal_x, normal_y}` of the first collider the segment from (x1, y1) to (x2, y2) hits, or nil: the normal points out of the surface hit, `(0, -1)` on flat ground, tilted on a slope, and is `(0, 0)` for a ray that starts inside a collider. Sensors are ignored, and so is the entity `exclude_id` (pass the caster when the ray starts inside it). Sees bodies as of the last physics step |
| `query_point(x, y [, options])` | Ids of the entities whose colliders contain the point, nearest first (by the distance to their body's position). Options: `sensors = true` (trigger zones count too), `exclude` (an entity id, e.g. the one asking), `tag` (only entities with that tag). Inactive entities aren't found; sees bodies as of the last physics step |
| `query_rect(x, y, width, height [, options])` | Ids of the entities whose colliders overlap the rectangle (x, y: its top-left corner), nearest to its middle first; options as for `query_point` |
| `query_circle(x, y, radius [, options])` | Ids of the entities whose colliders overlap the circle, nearest to its center first: an explosion's blast, what an enemy sees; options as for `query_point` |
| `set_gravity(x, y)` | Global gravity (+y is down; default `(0, 50)`, restored on every Play) |
| `find_path(scene_id, from_x, from_y, to_x, to_y [, options])` | The shortest way between two places, through a tilemap's cells (option `tilemap`) or cells of `cell` units (32) no collider blocks but sensors and `ignore`'s (an id or a list): a list of `{x, y}`, the middles of the cells it goes through (from the start's), or nil. Options `tilemap`, `cell`, `diagonal` (true: eight ways, never cutting corners), `max_cells` (4096), `ignore`, `corners` (true: only its ends and where it turns); see [pathfinding.md](pathfinding.md) |
| `add_joint(entity_id, other_id, kind [, options])` | Join the entity's body to `other_id`'s (nil: a fixed point in the world) where they are, and return the joint's id: `kind` is `"hinge"`, `"slider"`, `"rope"`, `"spring"` or `"weld"` (see [physics.md](physics.md#joints)). Options, like the `joint_*` attributes: `x`, `y` (where on the entity, from its top-left; its middle by default), `to_x`, `to_y` (a rope's or spring's other end, from this end), `length`, `min`, `max` (a hinge's degrees, a slider's distance), `angle` (a slider's direction), `motor_speed`, `motor_force`, `stiffness`, `damping`, `collide`. Unknown options, an entity without a body, or one joined to itself raise errors. A grappling hook: `add_joint(player, nil, "rope", {to_x = hook_x - x, to_y = hook_y - y})` |
| `remove_joint(joint_id)` | Take a joint away (cut the rope); returns whether there was one |
| `set_joint_motor(joint_id, speed [, force])` | Drive a hinge (degrees per second, clockwise for a positive speed) or a slider (units per second); 0 holds it still, `force` caps it. Returns whether the joint exists; for a rope, a spring or a weld it raises an error |
| `get_joint(entity_id)` | The id of the joint the entity's `joint` attributes made, or nil: a wheel's axle to drive, a rope to cut |
| `set_gravity_scale(entity_id, scale)` | How strongly gravity pulls the entity's body while it plays: 1 as usual, 0 not at all, 2 twice as much; its `gravity_scale` attribute stays. Returns whether the entity has a body |

```lua
function update(scene_id, entity_id)
    -- Standing on something? Look 2 px below the feet (a 32 x 32 sprite)
    local x = get_attribute(scene_id, entity_id, "x")
    local y = get_attribute(scene_id, entity_id, "y")
    local ground = raycast(x + 16, y + 32, x + 16, y + 34, entity_id)
    if ground and is_key_just_pressed("Space") then
        set_velocity(entity_id, 0, -260)
    end
end
```

Input actions are the project's named controls (Project → Input Actions in
the editor, see [input.md](input.md#input-actions)): `"jump"` can stand for
Space, W and gamepad A, so scripts don't check each of them, and players can
rebind it.

| Function | Notes |
|---|---|
| `is_action_pressed(action)` | True while the action is held, through any of its bindings. An action the project doesn't have raises an error listing those it has |
| `is_action_just_pressed(action)` / `is_action_just_released(action)` | True only on the frame the action went down / up (a key tapped within one frame counts as both) |
| `get_action_strength(action)` | How far it's held, from 0 to 1: a stick or trigger bound to it holds it part way; it's pressed from its threshold on (0.5 unless the project sets another) |
| `get_action_axis(negative, positive)` | The strength of `positive` minus that of `negative`, from -1 to 1: `get_action_axis("left", "right")` to run, as fast as the stick is pushed |
| `get_action_bindings(action)` | The action's bindings, e.g. `{"key:Space", "pad:a"}` (written as in [input.md](input.md#input-actions)) |
| `set_action_bindings(action, bindings)` | Rebind an action, or add one, until the game stops (the next run starts with the project's bindings; keep a player's choice with `save_data`). Invalid bindings raise an error |
| `get_just_pressed_binding()` | Whatever went down this frame as a binding (`"key:Q"`, `"mouse:left"`, `"pad:y"`, `"pad:left_x-"`), or nil: for "press a key" menus |

```lua
function update(scene_id, entity_id)
    -- Run with the left / right actions (keys, d-pad or stick), jump with jump
    local _, vy = get_velocity(entity_id)
    if is_action_just_pressed("jump") then
        vy = -320
    end
    set_velocity(entity_id, 200 * get_action_axis("left", "right"), vy)
end
```

Keys, mouse buttons and gamepads, read directly:

| Function | Notes |
|---|---|
| `is_key_just_pressed(key)` | True only on the frame the key went down, even if it was released before the frame ended. Key names are egui's (`"Space"`, `"A"`, `"ArrowUp"`), case-insensitive; unknown names raise an error |
| `is_key_just_released(key)` | True only on the frame the key went up |
| `is_key_pressed(key)` | True while held |
| `is_mouse_pressed(button)` | True while held: `"left"`, `"right"` or `"middle"` (also `"MouseLeft"` etc.) |
| `is_mouse_just_pressed(button)` / `is_mouse_just_released(button)` | True only on the frame the button went down / up |
| `get_mouse_position()` | `{x, y}` in world coordinates: where the pointer is in the game, through the camera (the same in the editor and in exported games) |
| `get_mouse_screen_position()` | `{x, y}` in the camera frame's pixels, the coordinates `draw_text` uses: (0, 0) is the frame's top-left corner |
| `get_scroll_delta()` | `{x, y}`; zero when not scrolling |
| `is_gamepad_pressed(button [, pad])` | True while a gamepad button is held: `"a"`, `"b"`, `"x"`, `"y"` (named after their place on an Xbox pad: on a PlayStation pad, cross, circle, square, triangle), `"lb"`, `"rb"`, `"lt"`, `"rt"`, `"back"`, `"start"`, `"ls"`, `"rs"` (stick clicks), `"up"`, `"down"`, `"left"`, `"right"` (the d-pad). `pad` counts from 1 in the order the pads connected; without it, any pad counts |
| `is_gamepad_just_pressed(button [, pad])` / `is_gamepad_just_released(button [, pad])` | True only on the frame the button went down / up |
| `get_gamepad_axis(axis [, pad])` | `"left_x"`, `"left_y"`, `"right_x"`, `"right_y"`: -1 to 1, +y **down** like the world; `"lt"`, `"rt"` (triggers): 0 to 1. Dead zones are applied (see [input.md](input.md#gamepads)). Without `pad`, the first pad where the axis isn't at rest; 0 without a pad |
| `get_gamepad_count()` | How many gamepads are connected |

```lua
function update(scene_id, entity_id)
    -- Shoot towards the pointer
    if is_mouse_just_pressed("left") then
        local target = get_mouse_position()
        local x = get_attribute(scene_id, entity_id, "x")
        local y = get_attribute(scene_id, entity_id, "y")
        local bullet = spawn(scene_id, "prefabs/bullet", x, y)
        local dx, dy = target.x - x, target.y - y
        local length = math.max(math.sqrt(dx * dx + dy * dy), 1)
        set_velocity(bullet, dx / length * 400, dy / length * 400)
    end
end
```

In the editor, the game gets the keyboard unless an editor text field has
focus, and mouse buttons and the scroll wheel only while the pointer is over
the game, not over panels or the play buttons; a press that starts on the
game stays the game's until it's released, wherever the pointer goes.

Drawing and animation:

| Function | Notes |
|---|---|
| `play_animation(scene_id, entity_id, frames [, options])` | Play frames of the entity's sprite sheet (it needs a `frame_size`, see [render.md](render.md)) or atlas: `frames` like `"0-3"` or `"0,1,2,1"`, or a tag of the entity's atlas (`"run"`, played as the atlas times it; see [render.md](render.md#texture-atlases)). Options: `fps` (default 10), `loop` (default true), `restart`. Playing the animation that is already playing keeps it running, so it can be called every frame; other frames, or `restart = true`, start over. Creates the animation attributes the entity lacks; invalid frames or options raise an error |
| `play_clip(scene_id, entity_id, path [, options])` | Play a keyframe clip file (see [animation.md](animation.md)) on an entity: sets its `clip` attribute to `path` (project-relative) and, starting over when that isn't the clip playing (or with `restart = true`), its `clip_time` to 0, so it can be called every frame. Options: `loop` (sets `clip_loop`; the clip's own setting without it), `speed` (sets `clip_speed`, at least 0), `restart`. Invalid options raise an error; a clip file that can't be read is reported once while it should play. An entity with a state machine (`animator`) plays the clips its states say instead: scripts lead it by the attributes its transitions test, and send it to a state by setting its `animator_state` (see [animation.md](animation.md#state-machines)) |
| `stop_clip(scene_id, entity_id)` | No clip plays on the entity (its `clip` is emptied); it stays as the clip left it |
| `emit_particles(scene_id, entity_id, count [, x, y])` | A burst of `count` particles (at most 1,000) from a particle emitter (an entity with `particle_rate`, see [render.md](render.md#particles)), where it is in the world or at `x`, `y`. The particles play out even if the emitter is removed right after. Errors for an entity that isn't an emitter |
| `draw_text(text, x, y [, options])` | Draw text over the game for the current frame; call it every frame, from `update`. Numbers are converted to text. `x`/`y` (the top of the text) and sizes are in the camera frame's pixels: (0, 0) is its top-left corner, the frame is the camera's `width` × `height`, and the text scales with it like the sprites. Options: `size` (font height, default 24), `color` (`"#rrggbb"` or `"#rrggbbaa"`, default white), `align` (`"left"`, `"center"` or `"right"` of `x`; default left), `font` (a `.ttf` or `.otf` file of the project, e.g. `"assets/fonts/pixel.ttf"`: drawn in the default font the first frame, and if the file isn't a font; characters it lacks come from the default font), `world` (true: `x`/`y` and sizes are in world units, and the text is drawn in the world, moving and zooming with the sprites, over them: a label over an enemy). Text stays on screen while the game is paused or over |
| `measure_text(text [, options])` | `width, height` of the text as `draw_text` draws it, in the same units: to center it, or fit a box to it. Options: `size`, `font`. Measured while the game is drawn (an error before its first frame) |

```lua
function update(scene_id, entity_id)
    draw_text("Score: " .. script_state.state.score, 10, 10, {size = 28, color = "#ffd84a"})

    -- Frames 0-3 of the sheet while running, frame 4 while standing still
    if is_key_pressed("ArrowRight") then
        play_animation(scene_id, entity_id, "0-3", {fps = 12})
    else
        play_animation(scene_id, entity_id, "4")
    end
end
```

Game UI, drawn over the game for the current frame like `draw_text` (call
these every frame, from `update`; positions and sizes in the camera frame's
pixels; later drawings cover earlier ones). The shapes take `world = true`
to draw in the world instead, in world units:

| Function | Notes |
|---|---|
| `draw_rect(x, y, width, height [, options])` | A filled rectangle: panels, health bars. Options: `color` (default white), `radius` (corner radius, default 0), `outline` (a color), `outline_width` (default 2 with an outline), `world` |
| `draw_line(x1, y1, x2, y2 [, options])` | A line: aim lines, paths. Options: `color` (default white), `width` (default 2), `world` |
| `draw_circle(x, y, radius [, options])` | A filled circle centered on (x, y): ranges, targets (a transparent `color` leaves its outline). Options: `color` (default white), `outline`, `outline_width` (default 2 with an outline), `world` |
| `draw_image(path, x, y [, options])` | An image file (project-relative path): icons, lives. Without `width` and `height` it has its own size; with one of them, its proportions. Options: `width`, `height`, `color` (tint), `opacity` (0 to 1), `world` |

Colors are `"#rrggbb"` or `"#rrggbbaa"`; unknown options, values of the
wrong type and negative sizes raise an error.

**Widgets.** Buttons, text fields, labels, sliders, checkboxes, dropdowns
and lists are drawn over the game (not in the world). Each takes its place
after its own arguments, `x, y, width, height`, or none between `ui_layout`
and `ui_end`, where the layout places it. Their options include those every
widget takes: `width` and `height` (its size in a layout), `size` (text
height), `color` (its text), `background`, `hover` (the background under
the pointer or with the focus), `pressed`, `accent` (what's chosen: a
slider's filled part, a checked box, a selected row), `radius`, `outline`,
`outline_width`, `focus` (the focus outline's color) and `font` (a font
file: one with Chinese characters to show them); what they don't give comes
from the style (`ui_style`). The widgets that take the focus also take
`default` (true: it takes the focus when the widgets appear, so Enter or
gamepad A use it right away).

| Function | Notes |
|---|---|
| `button(label [, x, y, width, height] [, options])` | Returns whether it was clicked this frame (pressed and released with the left mouse button on it, or pressed with Enter or gamepad A while it has the focus) and whether it has the keyboard and gamepad focus. It's lighter while hovered or focused, darker while pressed, and outlined while focused. Options: `focusable` (false: keyboard and gamepad never focus it, e.g. a button over the game while playing), `id` (who the button is, when its label changes), `default` |
| `text_field(id [, x, y, width, height] [, options])` | A box the player types into; returns its `text`, whether it was submitted this frame (Enter or gamepad A while it has the focus) and whether it has the focus. The text is the script's: pass it in with the `text` option every frame and keep what comes back (`name = text_field("name", 440, 300, 400, 50, {text = name})`). With the focus, typing (and pasting, and an input method's Chinese or Japanese) adds at the end, Backspace erases, and the game's key checks and actions don't see the keyboard. Options: `text`, `placeholder` (shown dimmed while it's empty), `placeholder_color`, `max_length` (characters, default 32, at most 1000), `default` |
| `label(text [, x, y, width, height] [, options])` | Text in a widget's place, centered vertically and cut at its edges: titles, captions in a layout. Option: `align` (`"left"`, the default, `"center"` or `"right"`) |
| `slider(id, value [, x, y, width, height] [, options])` | Returns the value and whether the player changed it this frame: dragged with the mouse (from a press on it, wherever the pointer goes), or moved with the left and right arrows (or the d-pad) while it has the focus, a step at a time and again while held. The value passed in stands as it is (kept between `min` and `max`) unless the player moves it. Options: `min` (default 0), `max` (default 1), `step` (default 0: any value; the keys move it a twentieth of the range), `default` |
| `checkbox(id, label, checked [, x, y, width, height] [, options])` | A box and its label; returns whether it's checked and whether that changed this frame: a click on the box or the label, or Enter or gamepad A while it has the focus. Option: `default` |
| `dropdown(id, choices, index [, x, y, width, height] [, options])` | One of `choices` (a list of strings): returns the chosen one's index (from 1; nil for none) and whether it changed this frame. A click, or Enter or gamepad A while it has the focus, open its list below it, over everything drawn that frame (on its background made opaque); there the up and down arrows (or the d-pad) move, a click or Enter choose, the wheel scrolls, and Esc, gamepad B or a click elsewhere close it (the game's key checks and actions don't see that Esc or B). The pointer on the open list is the dropdown's: widgets under it don't see it. Options: `placeholder` (shown without a choice), `rows` (most rows the list shows at once, default 8), `default` |
| `list(id, items, index [, x, y, width, height] [, options])` | Rows of `items` (strings), the one at `index` selected: returns that index (from 1; nil for none) and whether it changed this frame, by a click on a row or the up and down arrows (or the d-pad) while it has the focus, again while held. The wheel scrolls it, and the row the keys select comes into view. Only the rows in view are read: a list of thousands costs what it shows. Options: `row_height` (default 1.6 text heights), `default` |
| `ui_clicked(scene_id, entity_id)` | Whether the entity, a button UI element, was clicked since scripts last ran (a script handling the buttons of a menu made in the editor). UI elements (see [render.md](render.md#ui-elements)) are drawn after the frame's `update`s, under what scripts drew; their buttons work as `button`'s do (the pointer, the focus, Enter and gamepad A), each known to the focus by its entity |
| `ui_layout(x, y, width [, options])` | Start a layout: widgets drawn without a place until `ui_end` go in it one after another, in a column (each its full width and the style's `height` high) or, with `direction = "row"`, side by side (each the style's `width` wide, or sharing the row's width with `columns`, as high as the row). `ui_layout([options])` inside a layout starts one in its next place (`width` for its width there). Options: `direction` (`"column"`, the default, or `"row"`), `spacing` (between widgets, default 8), `padding` (around them, default 0), `height` (a row's), `columns`, `width`, and `background`, `radius`, `outline`, `outline_width` for a panel behind it, sized to what it holds |
| `ui_end()` | End the innermost layout; returns its width and height, and a layout it's in goes on after it. Layouts left open when the frame's scripts end are closed, and reported once |
| `ui_space([amount])` | Room in the innermost layout before its next widget: `amount`, or the layout's spacing |
| `ui_style([options])` | What widgets drawn after it look like unless their options say otherwise, until it's called again; a new scene keeps it, a new game starts with the engine's look, and `ui_style()` goes back to it. Options: those every widget takes (`width` and `height` its sizes in layouts), `field` (the background of text fields, lists, check boxes and slider tracks) and `focus_width` |

A widget is known by its id (a button by its label, or `id`) for the focus
and for what it remembers between frames: a slider being dragged, a
dropdown's open list, a list's scroll. That's forgotten when it isn't drawn
for a frame; give the widgets drawn in a frame different ids.

**Focus.** One widget at a time has the keyboard and gamepad focus. The up
and left arrows, Shift+Tab, the d-pad's up and left and the left stick
pushed up or left move it to the previous widget, in the order they're
drawn; the down and right arrows, Tab and the other directions to the next
one, wrapping around at the ends. The stick moves it once per push. A
focused widget keeps the arrows it uses: a slider the left and right ones
(and the d-pad's), a list and an open dropdown the up and down ones, and a
text field the left and right ones and the keyboard; the others still move
the focus, and the key that brings the focus to a widget doesn't also move
its value. The mouse moving over a widget focuses it (over an open
dropdown's list, the dropdown); a text field takes the focus when clicked,
and leaves it with Esc or a click beside it (keys pressed while it has the
focus, that Esc too, stay the field's until released). Without a `default` widget,
none has the focus until one of those moves it.

```lua
-- A title screen: Play has the focus first, so Enter or gamepad A start
function update(scene_id, entity_id)
    draw_rect(440, 180, 400, 330, {color = "#10142080", radius = 12})
    draw_text("My Game", 640, 210, {size = 48, align = "center"})
    if button("Play", 540, 300, 200, 60, {default = true}) then
        change_scene("level 1")
    end
    if button("Quit", 540, 390, 200, 60) then
        quit()
    end
end
```

```lua
-- An options menu: the layout places the widgets in a panel
local volume = load_data("volume") or 0.8
local difficulty = load_data("difficulty") or 2
local subtitles = load_data("subtitles") or false
function update(scene_id, entity_id)
    ui_layout(440, 120, 400, {padding = 20, spacing = 12, background = "#101420e0", radius = 12})
    label("Options", {size = 36, height = 50, align = "center"})
    volume = slider("volume", volume, {step = 0.05})
    subtitles = checkbox("subtitles", "Subtitles", subtitles)
    difficulty = dropdown("difficulty", {"Easy", "Normal", "Hard"}, difficulty)
    ui_space()
    ui_layout({direction = "row", columns = 2})
    if button("Save", {default = true}) then
        save_data("volume", volume)
        save_data("difficulty", difficulty)
        save_data("subtitles", subtitles)
    end
    if button("Back") then change_scene("title") end
    ui_end()
    ui_end()
    set_group_volume("music", volume)
end
```

Audio:

| Function | Notes |
|---|---|
| `play_sound(path [, options])` | Returns a play id, or nil when nothing can be played (missing file, no audio device; reported once per file). `options` is a table with `volume` (1.0 plays as recorded, 0.5 at half the amplitude; default 1.0), `loop` (start over at the end until stopped; default false), `group` (its volume group: `"sfx"` unless given) and `fade_in` (seconds to fade in from silence). `x` and `y` play it at that place in the world, `follow = entity_id` where an entity is (its middle), following it: louder the nearer it is to the middle of the camera's frame, silent `max_distance` away (twice the frame's width unless given), and panned to its side (see [audio.md](audio.md#placed-sounds)); a looping sound following an entity stops when the entity is removed. Unknown options, negative volumes, `x` without `y`, and `x` and `y` with `follow` raise an error |
| `set_sound_position(play_id, x, y)` | Move a sound played at a place (`x` and `y`, or `follow`, which it stops following). An error for a sound that wasn't; nothing for nil or a sound that ended |
| `play_music(path [, options])` | Make a file the music, which loops in the `"music"` group; returns its play id, or nil. Options: `volume`, `crossfade` (seconds the music playing takes to fade out while this one fades in; 0, the default, switches at once), `loop` (default true). If that file is the music already, it plays on, fading to the new volume. Music carries over scene changes |
| `stop_music([seconds])` | Fade the music out over `seconds` (at once without) and stop it |
| `fade_sound(play_id, volume, seconds)` | Fade a playing sound's volume to `volume` over `seconds`, smoothly; accepts nil |
| `set_sound_volume(play_id, volume)` | Change a playing sound's volume; accepts nil |
| `set_group_volume(group, volume)` | Scale every sound of a volume group (`"sfx"`, `"music"`, or a name of your own), playing or started later: settings menus. Back to 1.0 when the game stops |
| `get_group_volume(group)` | A group's volume: 1.0 unless set |
| `set_master_volume(volume)` | Scales every sound, playing or started later; back to 1.0 when the game stops |
| `stop_sound(play_id [, seconds])` | Stop a sound, fading it out over `seconds` if given (it plays until it's silent); accepts nil |
| `is_sound_playing(play_id)` | False for nil; a looping sound plays until stopped |
| `stop_all_sounds()` | |

A sound plays at its own volume times its group's times the master volume.

```lua
function init(scene_id, entity_id)
    -- Each level asks for its music: a new track crossfades, the same one
    -- plays on
    play_music("assets/sounds/forest.ogg", {volume = 0.5, crossfade = 1})
    -- The player's setting, kept between runs
    set_group_volume("music", load_data("music_volume") or 1)
end
```

Tilemaps (see [scene.md](scene.md#tilemaps); cells are `column, row`
integers, and the entity must have a tilemap):

| Function | Notes |
|---|---|
| `get_tile(scene_id, entity_id, column, row)` | The tile number in the cell, or nil when it's empty |
| `set_tile(scene_id, entity_id, column, row, tile)` | Put a tile in the cell, or empty it with nil; returns whether the cell changed. The map grows as needed (up to 1024 columns and rows, with columns and rows from -1,048,576 to 1,048,576); a cell it can't add raises an error. A tilemap in the playing scene has its collider updated for that cell, which costs the same on a map of any size |
| `fill_tiles(scene_id, entity_id, column, row, columns, rows, tile)` | Put a tile (nil empties) in the `columns` × `rows` cells from (column, row): open a door, build a bridge. Returns how many cells changed; a rectangle the map can't take raises an error and changes nothing |
| `flood_fill_tiles(scene_id, entity_id, column, row, tile)` | A paint bucket: the cell and every cell connected to it through sides that holds what it holds, within the bounds of the map's tiles. Returns how many cells changed |
| `set_terrain(scene_id, entity_id, column, row, terrain)` | Paint the cell with the tilemap's terrain named `terrain` (nil empties it): the cell gets the terrain's tile that fits its neighbors, and the terrain's cells around it fit themselves to it (see [scene.md](scene.md#terrains)): digging, building. Returns how many cells changed; an unknown terrain, or one without tiles, raises an error |
| `get_terrain(scene_id, entity_id, column, row)` | The name of the terrain whose tile the cell holds, or nil |
| `get_tile_cell(scene_id, entity_id, x, y)` | `column, row` of the cell containing the world position |

```lua
-- Break the block the player bumps from below
local column, row = get_tile_cell(scene_id, ground_id, x + 8, y - 1)
if get_tile(scene_id, ground_id, column, row) == BRICK then
    set_tile(scene_id, ground_id, column, row, nil)
end
```

Save data (kept between runs of the game; see [save.md](save.md)):

| Function | Notes |
|---|---|
| `save_data(key, value)` | Save a boolean, number, string, or a table of those (a list, or with string keys); `nil` removes the key. Written to disk right away; returns false (and logs why) when writing failed, the value then lasting until the game stops. Unsupported values raise an error |
| `load_data(key)` | The value saved under the key, or nil |

```lua
function init(scene_id, entity_id)
    script_state.state.best = load_data("best") or 0
end

-- ...when the round ends:
--     state.best = math.max(state.best, state.score)
--     save_data("best", state.best)
```

Scenes and entities:

| Function | Notes |
|---|---|
| `add_entity(scene_id, name)` | Returns the new entity's id |
| `remove_entity(scene_id, entity_id)` | Removes the entity and everything under it, and their physics bodies; returns whether it existed. In the playing scene, their `on_destroy` hooks run first, parents first |
| `create_physical_entity(scene_id, name, x, y, z)` | Entity with the Physics template attributes at the given position (no body until `add_entity_to_physics_engine`) |
| `set_x` / `set_y` / `set_z(scene_id, entity_id, value)` | Entities with a physics body are teleported (velocity is kept). A child's are relative to its parent |
| `set_position(scene_id, entity_id, x, y)` | Sets x and y (a child's relative to its parent), teleporting the body if any; z untouched |
| `add_image(entity_id, path)` | Active scene |
| `set_script(entity_id, path)` | Make `path` the only script of an entity of the playing scene, in place of those it runs; it starts next frame (with `init`). The scripts it replaces stop, with their timers and tweens |
| `add_script(entity_id, path)` | Run `path` for an entity of the playing scene too, after its other scripts, from next frame on; a script it runs already raises an error |
| `remove_script(entity_id, path)` | Stop running `path` for an entity of the playing scene, with the timers and tweens its instance made; returns whether the entity ran it |
| `send(entity_id, name, ...)` | Call the function `name` of the entity's scripts, as its instance; see [Instances and `self`](#instances-and-self) |
| `list_entities_name_x_y(scene_id)` | Array of `{id, name, x, y}` |
| `get_entity_name(scene_id, entity_id)` | Name, or nil if the entity no longer exists |
| `find_entity(scene_id, name)` | Id of the scene's first entity with that name, or nil |
| `find_entities(scene_id [, {tag = ..., name = ..., inactive = true}])` | Ids of the scene's entities with that tag and that name (both optional), in the scene's order; only active ones unless `inactive = true` |
| `add_tag(entity_id, tag)` / `remove_tag(entity_id, tag)` | Tag or untag an entity of the playing scene (tags are also edited in the inspector); return whether it changed. A tag is 1 to 64 characters, without commas or spaces around it |
| `has_tag(entity_id, tag)` / `get_tags(entity_id)` | Whether an entity has a tag; its tags, `{"enemy", ...}` |
| `set_visible(entity_id, visible)` / `is_visible(entity_id)` | Hide or show an entity of the playing scene, and what's under it: a hidden one still plays (its scripts run, its body collides). `is_visible` says whether it's drawn: visible and active, and so are its parents |
| `set_active(entity_id, active)` / `is_active(entity_id)` | Set an entity aside or bring it back, with everything under it (`is_active` says whether it and its parents are active): an inactive entity isn't drawn, its body neither moves nor collides (nor is found by queries), its animations stand still and its emitters give off nothing, and its scripts' hooks don't run (its `init` waits until it's active); functions `send` calls on it run, and the timers its scripts made go on (so it can reactivate itself). For pools of bullets, doors, pickups that come back |
| `spawn(scene_id, template, x, y)` | Copy a template entity, with everything under it, to (x, y) and return the copy's id; see [Scenes and prefabs](#scenes-and-prefabs) |
| `set_parent(entity_id, parent_id)` | Put an entity under another (`nil`: make it top-level), where it is; see [Parents and children](#parents-and-children) |
| `get_parent(entity_id)` / `get_children(entity_id)` | The id of the entity it's under, or nil; the ids of those right under it, in the scene's order |
| `get_world_position(entity_id)` / `set_world_position(entity_id, x, y)` | `x, y` of its top-left corner in the world; move it so it's there (its body too) |
| `get_world_rotation(entity_id)` | Its rotation and its parents' together, in degrees |
| `change_scene(scene [, options])` | Switch to another scene, given by name or id, once the current hooks finish, or with options through a transition; an unknown scene raises an error. See [Scenes and prefabs](#scenes-and-prefabs) |

Attributes:

| Function | Notes |
|---|---|
| `get_attribute(scene_id, entity_id, name)` | Number, boolean, string or `{x, y}` table; nil if missing |
| `set_attribute(scene_id, entity_id, name, value)` | Coerces the value to the attribute's type; errors on a mismatch, a missing attribute, or an Integer out of range. Setting `x`, `y` or `position` moves the physics body |
| `has_attribute(scene_id, entity_id, name)` | |
| `create_attribute_float` / `_bool` / `_string` / `_int(scene_id, entity_id, name, value)` | |
| `create_attribute_vector2(scene_id, entity_id, name, x, y)` | |
| `update_entity_attribute_bool(scene_id, entity_id, name, value)` | Sets a Boolean attribute |

Game flow: `end_game()` ends the game; the runtime freezes on the current frame
in the `Ended` state. `quit()` leaves it (see [The window](#the-window)).

Modules and data files (see [Modules and data files](#modules-and-data-files)):

| Function | Notes |
|---|---|
| `require(name)` | The module `assets/scripts/<name>.lua` (or `<name>/init.lua`): what it returns, else its top-level variables; run once a session |
| `load_json(path)` | A JSON file under `assets/`, as Lua values; read every call |
| `load_text(path)` | A file under `assets/`, as a string; read every call |

## Parents and children

An entity can be put under another, its parent: in the editor's hierarchy,
or with `set_parent(entity_id, parent_id)`. Its `x`, `y`, `rotation` and `z`
are then relative to its parent's, so it moves, turns and is drawn with it:
a hat on the player, a turret on a tank, a camera that follows the player
(the camera entity under the player entity). It's active and visible only
while its parent is, and `remove_entity` and `spawn` take everything under
an entity along.

```lua
-- Picked up: the sword stays where it is, and goes with the player from
-- now on; then it's put in the player's hand, 20 px right of its corner
set_parent(sword_id, player_id)
set_position(scene_id, sword_id, 20, 8)
local x, y = get_world_position(sword_id) -- where that is in the world
set_parent(sword_id, nil)                 -- dropped, where it is
```

`get_attribute(..., "x")`, `set_x` and `set_position` read and set an
entity's own `x` / `y`; `get_world_position` and `set_world_position` work
in the world. A fixed or kinematic child's physics body is carried by its
parent (a kinematic one also moves at its own velocity relative to it); a
dynamic child falls and bounces on its own, in the world (see
[physics.md](physics.md#children)).

## Pausing and the time scale

`set_time_scale(scale)` sets how fast game time goes by, from 0 to 10
(`MAX_TIME_SCALE`): 0.5 is slow motion, 2 fast forward, and 0 pauses the
game. Game time drives `delta_time` and `accumulated_time`, physics,
`fixed_update`, timers and tweens, animations, particles and the camera's
following and shaking. `update` hooks still run every frame, so a pause
menu keeps working: it reads input and draws as usual, and animates with
`real_delta_time`. Scene transitions and sounds go on in real time.
`get_time_scale()` reads it; every run of the game starts at 1. The
simulation runs at most 5 physics steps a frame, so fast forward beyond
that slows down.

```lua
function update(scene_id, entity_id)
    if is_action_just_pressed("pause") then
        set_time_scale(get_time_scale() == 0 and 1 or 0)
    end
    if get_time_scale() == 0 then
        draw_text("Paused", 480, 250, {size = 48, align = "center"})
    end
end
```

## The window

A game's menus quit it and change its window:

```lua
-- A settings screen
if button(is_fullscreen() and "Windowed" or "Fullscreen", 540, 300, 200, 50) then
    set_fullscreen(not is_fullscreen())
end
if button("Quit", 540, 370, 200, 50) then
    quit()
end
```

| Function | Notes |
|---|---|
| `quit()` | Leaves the game once the current pass of hooks finishes (like `end_game`): an exported game's window closes; in the editor, the game stops, as with Reset |
| `set_fullscreen(on)` | An exported game's window fills the screen, or stops filling it |
| `is_fullscreen()` | Whether it does, or will as asked |
| `set_window_size(width, height)` | The window's size when it isn't fullscreen, in the screen's points (its pixels at 100% scaling), rounded: 64 to 8192 a side, else an error. Asked while fullscreen, it applies once the window isn't |
| `get_window_size()` | `width, height` of the window, or what was asked for |
| `set_cursor(name)` | The mouse cursor over the game: `"default"`, `"none"` (hidden: draw your own at `get_mouse_screen_position()`), `"pointer"`, `"crosshair"`, `"text"`, `"grab"`, `"grabbing"`, `"move"`, `"not_allowed"`, `"wait"`, `"help"` (`CURSORS`). Back to the default when the game starts again |

The window changes from the next frame, and may take a few more; until it
has, scripts are told what they asked for. In the editor the game is drawn
in a view of the editor's window, which stays as it is: `set_fullscreen`
and `set_window_size` only change what `is_fullscreen` and
`get_window_size` say (the console says so once), so a settings menu can be
tried there; `get_window_size()` gives the view's size until a script sets
one. Window settings aren't kept between runs: save them with `save_data`
and apply them in the first scene's `init`. The game is scaled to fit the
window (see [runtime.md](runtime.md#painting-and-cameras)).

## Timers and tweens

Timers call a function later, and tweens move numeric attributes over time.
Both run on game time (they wait while the game is paused), at the start of
each frame before the `update` hooks, so updates see where tweens are. They
belong to the entity whose script made them (`init`, `update` or another
hook, or a timer's or tween's callback): they stop when it's removed, when
the scene changes and when the game stops. Calling them from a script's top
level, outside its hooks, is an error.

| Function | Notes |
|---|---|
| `after(seconds, fn)` | Call `fn` once, `seconds` of game time from now (at least 0: `after(0, fn)` runs it next frame). Returns an id for `cancel` |
| `every(seconds, fn)` | Call `fn` every `seconds` (above 0) until it returns `false` or is cancelled, at most once a frame: a shorter interval runs it once a frame. An error in `fn` stops the timer. Returns an id |
| `tween(entity_id, values, seconds [, options])` | Move attributes of an entity of the playing scene from where they are when the tween starts to `values` (e.g. `{x = 300, opacity = 0}`) over `seconds`. They must be Float or Integer attributes (Integers are rounded). Moving `x` or `y` moves the entity's physics body too; a kinematic body (a moving platform) moves at the tween's speed, so what rests on it is carried along and `get_velocity` says how fast it goes. Options: `ease` (`linear`, the default, `quad_in`, `quad_out`, `quad_in_out`, `cubic_…`, `sine_…`, `back_in`, `back_out`, `elastic_out`, `bounce_out`), `delay` (seconds before it starts), `loop` (`"restart"` or `"ping_pong"`: it never ends), `on_done` (a function called when it ends). Returns an id |
| `cancel(id)` | Stop a timer or tween; returns whether it was still there |

At most 10,000 timers and tweens wait at once (`MAX_TIMERS`); making more is
an error, which catches a script that makes them every frame.

```lua
function init(scene_id, entity_id)
    -- A coin that bobs forever, and fades out after 5 seconds (it has an
    -- opacity attribute: Add Feature > Sprite > Opacity in the inspector)
    local y = get_attribute(scene_id, entity_id, "y")
    tween(entity_id, {y = y - 8}, 0.6, {ease = "sine_in_out", loop = "ping_pong"})
    after(5, function()
        tween(entity_id, {opacity = 0}, 0.5, {on_done = function()
            remove_entity(scene_id, entity_id)
        end})
    end)
end
```

## Camera

The scene's camera (its default camera entity) can follow an entity and
shake. Both are done before the frame's `update` hooks, so an update that
places a background by the camera (`get_attribute(scene_id,
get_camera(scene_id), "x")`) puts it where the camera is painted.

| Function | Notes |
|---|---|
| `camera_follow(entity_id [, options])` | Keep the camera on an entity of the playing scene, from this frame on, until the scene changes, the entity is removed, or `camera_follow(nil)`. An entity with a physics body is followed by its middle, one without by its top-left corner, where it is in the world. Options (world units): `offset_x`, `offset_y` (aim ahead of or above it), `smoothing` (how far behind the camera lags, in seconds: the time to get about two thirds of the way; 0, the default, locks it on), `deadzone_width`, `deadzone_height` (a box in the middle of the frame the entity moves in without the camera moving), `bounds = {x = ..., y = ..., width = ..., height = ...}` (an area the frame stays inside: the level), `snap = true` (jump there at once, whatever the smoothing) |
| `camera_shake(strength, seconds)` | Shake the camera by up to `strength` world units on each axis, fading out over `seconds` (above 0). Shakes at once don't add up: the strongest counts |
| `get_camera(scene_id)` | The scene's camera entity id, or nil |

```lua
function init(scene_id, entity_id)
    -- Follow the player a moment behind, without showing past the level
    camera_follow(entity_id, {
        smoothing = 0.12,
        bounds = {x = 0, y = 0, width = 3520, height = 540},
    })
end

function on_collision(scene_id, entity_id, other_id)
    if get_entity_name(scene_id, other_id) == "spikes" then
        camera_shake(6, 0.3)
    end
end
```

The shake moves the camera itself, so a background exactly as large as the
frame should move with the camera to keep its edges out of sight.

## Scenes and prefabs

`change_scene("level 2")` (a scene's name or id) switches the game to another
scene once the current pass of hooks finishes: the scripts' updates, or the
collision hooks of one physics step. The scene starts over as it was when
the game started (switching to the current scene restarts it), and its
entities run `init` again. `script_state`, the scripts' variables and the
sounds that are playing carry over. Stop returns to the scene that was active
when Play started.

With options, the screen goes to the other scene through a transition:

```lua
change_scene("level 2", {transition = "fade", seconds = 0.6, color = "#000000"})
```

A color covers the camera frame over the first half of `seconds` (0.5 when
not given), the scene changes then, and the new one shows over the second
half. `transition` is `fade` (the default), or a wipe: `wipe_left`,
`wipe_right`, `wipe_up` or `wipe_down`, a band of the color sweeping across
in that direction; `color` is `"#rrggbb"` or `"#rrggbbaa"` (black when not
given), and `seconds = 0` cuts. Both scenes play during it: the one being
left until it's covered. Changes asked for while the frame is being covered
are ignored (pressing Play twice doesn't start the level twice); after the
change, another transition covers the new scene again from where it is. Text
drawn by scripts is covered too.

`spawn(scene_id, template, x, y)` copies an entity, with its attributes,
images and scripts and everything under it, puts the copy's top-left corner
at (x, y) in the world (top-level) and returns its id. Copies in the playing
scene get their physics bodies right away and run `init` on their first
frame. `template` is `"Scene/Entity"`, or `"Entity"`,
looked up in the scene `scene_id` first and then in the others. Templates are
copied as they were when the game started, so changing or removing them while
playing doesn't affect the copies.

A scene that never plays makes a prefab library: design the bullets, enemies
and coins in a scene named "prefabs", and keep another scene active.

```lua
function update(scene_id, entity_id)
    if is_key_just_pressed("Space") then
        local x = get_attribute(scene_id, entity_id, "x")
        local y = get_attribute(scene_id, entity_id, "y")
        local bullet = spawn(scene_id, "prefabs/bullet", x + 12, y - 8)
        set_velocity(bullet, 0, -400)
    end
end

function on_collision(scene_id, entity_id, other_id)
    if get_entity_name(scene_id, other_id) == "exit" then
        change_scene("level 2")
    end
end
```

## Global scripts

**Global scripts** run for the whole game, in every scene, rather than for
an entity: a game manager keeping the score and the lives, a HUD, a pause
menu, music that follows the scenes. The project lists them
(`ProjectMetadata::global_scripts`, edited in Project → Global Scripts…;
the runtime gets them with `set_global_scripts`), and each runs as one
instance, with its own `self`, from Play to Stop (`global_scripts.rs`):

| Hook | When |
|---|---|
| `init(scene_id)` | Once, before the first scene's scripts start |
| `on_scene_start(scene_id)` | When a scene starts (the first one, one switched to, one started again), before its scripts start: a manager sets up what they'll read |
| `update(scene_id)` | Every frame, after the scene's scripts: what it draws is on top of what they draw |
| `fixed_update(scene_id)` | Before every physics step, after the scene's scripts' |

```lua
-- assets/scripts/game.lua, a global script
function init(scene_id)
    self.score = 0
end

function add_score(points)
    self.score = self.score + points
end

function update(scene_id)
    draw_text("Score: " .. self.score, 20, 20, {size = 24})
end

-- In a coin's script: send("game", "add_score", 10)
```

- Global scripts run in the order the project lists them, and their
  instances have no `entity_id` or `scene_id` in `self`: their hooks get
  the playing scene's id.
- Other scripts call their functions with `send(name, function, ...)`, by
  the file's name without `.lua` (the first listed, if two share one).
- Their timers go on across scene changes (other timers stop with their
  scene), and they reload when their file changes, like any script.
- An error in a global script's `init` is reported once, and its other
  hooks wait until the file changes; the other global scripts run on.

## Example

Designer-defined attributes are the intended way to expose tuning knobs: add
an attribute in the Inspector and read it from the script.

```lua
function update(scene_id, entity_id)
    -- `jump_velocity` is a Float attribute on this entity, editable in the
    -- Inspector - no code changes needed to retune the game
    if is_action_just_pressed("jump") then
        local jump = get_attribute(scene_id, entity_id, "jump_velocity") or -260.0
        set_velocity(entity_id, 0.0, jump)
    end
end
```

`check_syntax(source)` parses a script without running it; the editor uses it
for live error reporting.

## Known limitations

- Breakpoints pause the game after the frame, not on the line (Lua can't
  wait mid-call), show the calls but not local variables (the engine's Lua
  runs without its `debug` library, which needs unsafe code), and stay on
  their line numbers when a file is edited. Functions the engine calls
  (`update`, hooks) have no name in the stack, only where they start.

- The focus moves among widgets in drawing order, not by direction on
  screen, and the keys and gamepad buttons that move and press it (and
  move sliders and lists) are also seen by the game's scripts
  (`is_key_just_pressed` and friends), like a click on a widget, except the
  keys while a text field has the focus (and the frame it leaves it).
  Gamepad buttons stay the game's, and so does the wheel scrolling a list.
- Text fields edit at the end only (no caret to move, no selection), show
  an input method's text once it's committed, and draw what the default
  font has: Chinese characters need a `font` with them.
- Widgets are drawn by scripts only (there's no placing them in the
  editor), over the game only, and in English-only layouts: labels don't
  wrap, and text longer than its widget is cut. Layouts place widgets in
  columns and rows of fixed sizes; nothing grows to fit its text.
- `ui_style` changes widgets drawn after it, in the order scripts run: a
  style set partway through a frame also applies to the widgets drawn
  before it from the next frame on, unless set back.
- A list selects one row and scrolls with the wheel and keys only (no
  dragging its scrollbar); a slider is horizontal. An open dropdown's list
  goes below it, even past the bottom of the frame.
- Tweening `x` or `y` of a fixed or dynamic body moves it to each new place
  (like `set_attribute`), without a velocity: only a kinematic body moves at
  the tween's speed, carrying what rests on it. Two tweens of one attribute
  both write it, and the later one wins.
- Timers fire at most once a frame, and on the frame's time: `after(0.01,
  ...)` waits for the next frame.
- `spawn` copies a template as it was when the game started; prefab
  instances placed in the editor (see
  [editor.md](editor.md#prefab-instances)) are ordinary entities while
  the game plays.
- `script_state` is shared by all scripts; key collisions are the script
  author's problem.
- Global scripts have no entity: no collision, click or animation hooks.
  What their widgets remember (focus, a list's scroll) starts over with
  each scene, like the scene scripts'.
- `require` looks in `assets/scripts` only. Tables a script made from a
  module before it reloaded (kept in `self`, say) keep the old version's
  functions. Data files are read whole at every call, and scripts write no
  files but their save data.
- `self` is set in the running instance's own file only: a function of
  another file (stored in `script_state`, say) sees its own file's `self`,
  which is `false` unless one of that file's instances is running.
- An entity's scripts share its attributes: two of them writing the same
  attribute both write it. `send` runs at once, inside the caller's call
  (sharing its time limit), so scripts sending each other back and forth
  without end run out of time.
- Entity ids are strings, re-parsed on every binding call.

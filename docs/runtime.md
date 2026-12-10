# Runtime (`src/runtime/`)

`GameRuntime` owns play mode: the state machine, the per-frame game loop, and
the plumbing between scenes, scripts, physics, audio and rendering. The editor
and the standalone player ([`src/player.rs`](../src/player.rs), which the
`rust-2d-game-player` program and exported games run: `player::run_project`
finds the game's project files in the `data` folder next to the executable,
or takes a folder) call `update(ctx, ui, viewport_rect)` every frame, which
is:

1. feed egui's input into the `InputHandler` (see below),
2. `tick(frame_dt)` — advance the simulation (headless, used directly by tests),
3. `paint(ui, viewport_rect)` — draw the scene (skipped when stopped).

## Input

`update` registers a click-only "game surface" widget over the viewport, and
gives the game:

- the keyboard, unless another egui widget has keyboard focus (in the
  editor: a text field);
- mouse buttons and the scroll wheel while the surface is the topmost widget
  under the pointer, or a press that started on it is still held, wherever
  the pointer goes (the runtime remembers that press: egui lets go of a
  click-only widget's once the pointer moves a few points). Widgets added
  later in the frame, like the editor's play buttons, and windows above it
  keep their clicks.

Then come the frame's gamepad events (see [input.md](input.md#gamepads)):
the system's gamepads, once `set_gamepads(true)` was called (exported games
and the editor do it; the gamepads open at the next `update`), and those
queued with `queue_gamepad_events`, e.g. by tests.

The project's input actions (see [input.md](input.md#input-actions)) are
given with `set_input_actions`; every `run()` hands them to the
`InputHandler` again, so bindings scripts changed with
`set_action_bindings` last only until the game stops.

It then maps the pointer's window position through the camera that paints
this frame (the free camera, or the game camera fitted into the viewport) and
records it in the `InputHandler`: in world coordinates, and in the camera
frame's pixels, the space `draw_text` lays text out in; the wheel's scroll
too, in the camera frame's pixels. `input()` returns the handler, e.g. for
tests.

## Ownership

The scene manager, physics engine, input handler and audio engine are
`Rc<RefCell<…>>` because Lua bindings hold handles to them (see
[scripting.md](scripting.md)). The `RenderEngine` is a plain field.
`get_scene_manager()`, `physics_engine()`, `input()`, `audio()`,
`render_engine()` and `scripting()` lend them out, e.g. for tests.

```mermaid
graph TD
    U["editor / player"] -->|"update() every frame"| GR[GameRuntime]
    GR --> SM["Rc&lt;RefCell&lt;SceneManager&gt;&gt;"]
    GR --> PE["Rc&lt;RefCell&lt;PhysicsEngine&gt;&gt;"]
    GR --> IH["Rc&lt;RefCell&lt;InputHandler&gt;&gt;"]
    GR --> AE["Rc&lt;RefCell&lt;AudioEngine&gt;&gt;"]
    GR --> RE[RenderEngine]
    GR --> LS[LuaScripting]
    LS -.->|bindings hold Rc handles| SM
    LS -.-> PE
    LS -.-> IH
    LS -.-> AE
```

## State machine

| Call | From → to | What happens |
|---|---|---|
| `run()` | Stopped → Playing | Activates the first scene if none is active, remembers the scenes' initial state, forgets the image sizes read so far (`scene::forget_image_sizes`, so changed images are read again), loads a fresh physics world (default gravity), starts a fresh Lua session, restores the project's input actions. Running from another state resets first |
| `pause()` / `resume()` | Playing ⇄ Paused | Simulation and audio freeze; the scene keeps rendering |
| script calls `end_game()` | Playing → Ended | Sounds stop and the last frame stays visible |
| script calls `quit()` | Playing → Stopped | As `reset()`; a runtime that owns its window then closes it (see [The window](#the-window)) |
| `reset()` | any → Stopped | Physics, render caches and audio cleared; scenes restored to their initial state |
| `restart()` | any → Playing | `reset()` then `run()` (the player's "play again") |

## One tick (while Playing)

1. The frame time is capped at 5 physics steps (1/12 s at 60 Hz). Slower
   frames run the whole game in slow motion, so scripts and physics always
   see the same time. That's the frame's real time; its game time is that
   times the scripts' time scale (`LuaScripting::time_scale`, set with
   `set_time_scale`: 0 pauses the game), capped the same way, and drives
   everything below. A scene transition under way moves on by the real
   time (a paused game still changes scenes), and halfway through changes
   the scene before the frame plays (see [below](#switching-scenes)).
2. Placed sounds are heard from the middle of the camera's frame as it is
   (`AudioEngine::set_listener`), and those following entities move to
   them (`move_followers`): sounds scripts play this frame start at their
   gains. This happens again at the end of the frame, after things moved
   (see [audio.md](audio.md#placed-sounds)).
3. `physics.begin_frame(frame_dt)` — forces scripts apply this frame act for
   this frame's duration.
4. Input actions are worked out from the frame's input
   (`InputHandler::update_actions`), then Lua (`update_time`):
   `accumulated_time += frame_dt`, `delta_time` and `real_delta_time` set,
   `keys_pressed` refreshed, timers that came due fire and tweens
   move on (see [scripting.md](scripting.md#timers-and-tweens)), the camera
   moves as `camera_follow` and `camera_shake` say (to where the entity it
   follows got in the last frame; see
   [render.md](render.md#following-shaking-and-transitions)), and every
   active entity's scripts' `update` runs (once per rendered frame, even
   while paused), seeing the camera where it will be painted. The project's
   global scripts (`set_global_scripts`, see
   [scripting.md](scripting.md#global-scripts)) run around them: their
   `init` (once a session) and `on_scene_start` (in a scene that just
   started) before, their `update` after. Then the scene's UI elements are
   drawn (under what scripts drew), and the buttons among them that were
   clicked call their scripts' `on_click` (see
   [render.md](render.md#ui-elements)).
5. Physics runs as many fixed steps (`1/target_fps`) as the accumulated game
   time allows. Before each, the scripts' `fixed_update` hooks run, the
   global scripts' after the scene's (`run_fixed_update`, skipped when no
   script has one); after **each step**,
   `on_collision_end` and `on_collision` fire for the contacts that step
   ended and started, so short contacts aren't missed between frames.
6. State machines send their entities to the states their attributes
   lead to, then keyframe clips play on by the frame time (the clips of
   states just entered blending in), moving the bodies of the entities
   they move, and the events they passed reach the scripts'
   `on_animation_event` (see [animation.md](animation.md)). Sprite sheet
   animations advance by the frame time, and so do particles, adding the
   bursts scripts asked for (see [render.md](render.md#particles)), and
   animated tiles.
7. Finished sounds are reaped.

When a script calls `end_game()` or `change_scene()`, the request takes
effect as soon as the pass of hooks that made it finishes (step 4, or one
physics step's `fixed_update` or collision hooks), and the rest of the tick
is skipped; a
`change_scene` with a transition starts the transition instead, and the
tick goes on. Script
errors are logged to the editor console and never stop the loop.

## Debugging

- **Profile**: `tick` times its parts every frame (`FrameTimes`: scripts'
  `update`, `fixed_update` and collision hooks, physics steps, animation,
  the whole tick), and `paint` its painting; `profile()` keeps the last
  `PROFILE_FRAMES` (240) frames (`Profile::frames`, `last`, `average`).
  With `set_script_profiling(true)` it also has the last frame's time in
  each script file (`Profile::scripts`).
- **Breakpoints**: `set_breakpoints(&[(file, line)])` hands them to the
  scripts (see [scripting.md](scripting.md#breakpoints-and-profiling)); after
  a frame whose scripts reached one, the game pauses and `breakpoint()`
  tells where and the calls that led there, until it resumes. `step()`
  plays one frame of a paused game and pauses again.
- **Live editing**: `set_entity_attribute(entity, name, value)` sets an
  attribute of the running game's active scene (made if missing); a body
  follows a new `x` or `y`.

## Switching scenes

A game can span several scenes: a title screen, levels, a game-over screen.
`switch_scene(scene_id)`, which the `change_scene` script binding triggers,
makes another scene the active one while the game runs:

- The scene is replaced by a copy of how it was when the game started, so
  every visit starts it over; switching to the current scene restarts it.
- A new physics world is loaded from it, keeping the current gravity.
- Its scripted entities run `init` again, and their contacts and drawn text
  start empty (`LuaScripting::begin_scene`).
- The Lua session carries over: `script_state`, the scripts' variables, and
  the sounds that are playing.

The scene that was left keeps its state until it is entered again. `reset()`
restores every scene, and which one is active, to how they were at `run()`.
`switch_scene` fails when the game is stopped or the scene doesn't exist.

`change_scene_with(scene_id, Transition)`, which `change_scene` triggers when
given options, goes there through a transition (see
[render.md](render.md#following-shaking-and-transitions)): its color covers
the camera frame over the first half of its time, the scene changes as
above at the midpoint, at the start of a tick, and the new scene shows over
the second half. Both scenes play meanwhile: the old one until it's
covered, the new one from the midpoint. While the frame is being covered,
other changes with a transition are ignored, so a button pressed twice
doesn't change the scene twice; once the new scene shows, another one
covers it again from where the transition is. A change without a transition
(`switch_scene`) calls a transition off, and so do `reset()` and `run()`.
`transition_coverage()` says how much of the frame is covered (0 without a
transition).

## Save data

The runtime owns the game's `SaveData` (see [save.md](save.md)) and shares it
with every scripting session, so it outlives Stop and Play. A new runtime
keeps it in memory; `set_save_data` points it at a file (the player uses the
user's data folder, the editor the project's `saves/` folder), and
`save_data()` gives access, e.g. to clear it.

## Painting and cameras

`set_camera_mode` picks the view:

- `CameraMode::Game` (default, used by exported games): the scene's default
  camera entity, scaled to fit the viewport and letterboxed with black bars
  (see `render::game_view`).
- `CameraMode::Free { position, zoom }`: a camera controlled by the caller.
  The editor shows play mode through its own pan/zoom camera and draws the
  game camera's frame as a red rectangle.

Sprites (with `paint_scene`: on the GPU renderer, once `set_gpu` gave the
window's target, lit and post-processed as the scene's camera says; see
[render.md](render.md#effects-and-the-gpu-renderer)), then what scripts
drew in the world this frame, then what they drew over the game (text,
shapes, images and widgets, laid out in the camera frame; see
[render.md](render.md#text-and-game-ui)), then a scene transition under
way are clipped to the visible area. Shaders' `time` is the render clock
(`RenderEngine::clock`), the game's time. Parallax layers move from where
the scene placed its camera: each frame, the runtime gives the renderer
the camera frame of the active scene as the game started
(`set_parallax_origin`, from the scenes it restores on reset; see
[render.md](render.md#parallax-and-repeating-sprites)).
`update` hands the frame's egui context to the scripts first
(`LuaScripting::set_egui_context`): `measure_text` lays text out with its
fonts.
What scripts draw is collected while they run and cleared when the next
frame's scripts start, so a paused or ended game keeps showing it.

`set_pixel_art` draws the game's images for pixel art (see
[render.md](render.md#pixel-art)).

Collider outlines (a debugging aid) are drawn on top only after
`set_show_colliders(true)`: exported games never show them, and the editor
shows them while playing unless View → Collider Outlines is unchecked.

## The window

What scripts ask of the window (`quit`, `set_fullscreen`,
`set_window_size`, `set_cursor`; see
[scripting.md](scripting.md#the-window)) is applied at the end of `update`
(`LuaScripting::apply_window`):

- After `set_owns_window(true)` (the player), the game has the window to
  itself: requests become egui viewport commands (`Fullscreen`,
  `InnerSize`, and `Close` after `quit()`). `is_fullscreen` and
  `get_window_size` say what a script asked for until the window changes,
  then what it became (the player resizing it too); a size asked for while
  fullscreen is sent once the window isn't.
- Otherwise (the editor), `quit()` stops the game like `reset()`, the
  window stays as it is, and scripts are told what they asked for, the
  size being the game view's until they set one; the console says so once
  a session.

While the game plays or is paused, the cursor scripts set shows over the
game surface whenever the game has the pointer (as for its clicks);
`"default"` leaves the cursor to egui's widgets.

## Known limitations

- Scripts run once per rendered frame, so per-frame counters depend on the
  refresh rate; use `accumulated_time` for timing.
- Shared entities (`SceneManager::shared_entities`) never reach physics or
  scripts.
- In the editor, the game only advances while the Viewer tab is shown.
- Every scene stays in memory twice while playing: as played, and as it was
  at `run()`.
- Scripts can't tell whether a transition is under way, and the scene
  being left keeps playing until it's covered.

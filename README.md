# Rust 2D Game Engine

[![CI](https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/actions/workflows/ci.yml/badge.svg)](https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

A lightweight 2D game engine with a built-in visual editor, written in Rust.
Build scenes in the editor, write game logic in Lua, let
[rapier2d](https://rapier.rs) handle the physics, and export your game as a
standalone executable.

![The editor](docs/images/editor.png)

## Features

| Area | What you get |
|---|---|
| Editor | Scene hierarchy, inspector, file browser making new scripts, data files and folders, Lua script editor with live syntax checking and an API palette, click-to-select and drag-to-move in the viewport, tilemap painting with brush, line, rectangle and fill tools, multi-tile stamps and terrains that pick their edge and corner tiles (auto-tiling), prefab instances that follow their template, an animation timeline and a state machine graph, game UI placed by dragging in the camera frame, texture atlases picked frame by frame, undo/redo, play/pause/reset, console; a debugger for the game playing: frame and per-script profiler, live entities editable while it runs, breakpoints showing the line and the calls |
| Scenes | Scenes made of entities with named, typed attributes (numbers, booleans, strings, vectors), tags, and switches to hide them or set them aside; entities nest under others, moving, turning and showing with their parents; saved as portable JSON. Tilemaps (grids of tiles from a tileset image). Games switch scenes while playing (title screen, levels) and spawn copies of template entities (prefabs) |
| Physics | rapier2d bodies and colliders built from entity attributes: dynamic, kinematic and fixed bodies, characters that walk up and down slopes, jump, ride moving platforms and stop at walls, moved by their velocity (a platformer's player in a few lines of script), rotation, gravity scale, gravity fields, trigger zones, collision layers, raycasts and point, rectangle and circle queries, collision events; A* paths over tilemaps or around colliders; joints (hinges, sliders, ropes, springs, welds) with limits and motors, from attributes or scripts; tilemaps collide as one smooth surface, with one-way platforms |
| Scripting | Lua 5.4 scripts with `init` / `update` / `on_collision` / `on_collision_end` / `on_destroy` hooks; an entity can run several, each with its own `self`, and scripts call each other's functions with `send`; global scripts running in every scene (a game manager, a HUD); modules shared by scripts (`require`) and data files (JSON, text); quitting, fullscreen, the window's size and the mouse cursor for menus; a `fixed_update` hook at the physics rate; pausing and slow motion (time scale); timers and tweens (eased, looping, chained), save data kept between runs, hot reload while playing, and a sandbox |
| Animation | Keyframe clips (files the editor's timeline makes) moving an entity's attributes and its children's (cutout characters), eased key to key, with events that call scripts; state machines choosing the clip from an entity's attributes, blending one into the next; sprite sheet and texture atlas animation (Aseprite tags with their timing); tweens from scripts; kinematic bodies moved by clips and tweens carry what stands on them |
| Rendering | Sprites with rotation, scale, z-order, mirroring, opacity and tint, smoothed or crisp for pixel art; sprite sheets, and texture atlases from TexturePacker, Aseprite and others (trimmed frames stay still); tilemaps, drawing only the tiles on screen; parallax layers and sprites repeated across the view (endless backgrounds); particles; on the GPU (wgpu): blend modes (add, multiply, screen), WGSL shaders of the game's own, 2D lights with an ambient light and shadows cast by sprites and tilemaps, and post-processing (bloom, color grading, pixelate, vignette, a shader of the game's); text in the project's fonts, panels, lines, circles and images, over the game or in the world; game UI widgets (buttons, text fields players type into with input methods, sliders, checkboxes, dropdowns, scrolling lists, labels) placed by layouts, styled together, and used with the mouse, keyboard or a gamepad; UI elements (panels, labels, buttons, images, bars) placed in the editor, their buttons calling scripts; camera framing with letterboxing; a camera that follows an entity (smoothly, with a dead zone, within bounds) and shakes; fade and wipe transitions between scenes |
| Input | Keyboard, mouse (in world or camera frame coordinates) and gamepads, with just-pressed and just-released states; input actions (`"jump"`, `"left"`) bound to keys and gamepad controls in the editor, and rebindable by scripts |
| Audio | Sound effects and looping music (wav, ogg, mp3, flac) with smooth fades, music that crossfades from track to track, and volume groups (music, effects) for settings menus; sounds placed in the world, or following an entity, louder near the middle of the screen and panned to their side; runs fine without an audio device |
| Export | One click exports a standalone game for Linux, Windows or macOS in seconds, without compiling: the engine's player with your project's data, its window sized, fullscreen and with an icon as the project says |

## Getting started

```bash
# Linux (Debian/Ubuntu) build dependencies; macOS and Windows need none
sudo apt-get install -y build-essential pkg-config libasound2-dev \
  libx11-dev libxi-dev libxcursor-dev libxrandr-dev \
  libxkbcommon-dev libgl1-mesa-dev libwayland-dev

git clone https://github.com/gh0stintheshe11/Rust-2D-Game-Engine
cd Rust-2D-Game-Engine
cargo run --release            # launches the editor
```

On Linux, gamepads are the `gamepads` cargo feature, whose build also needs
`libudev-dev`: `cargo run --release --features gamepads`. Windows and macOS
builds always read gamepads.

Requires Rust 1.95 or newer. Prebuilt editor binaries for Linux, Windows and
macOS (Apple Silicon) are attached to each
[GitHub release](https://github.com/gh0stintheshe11/Rust-2D-Game-Engine/releases).
Building games from the editor needs the Rust toolchain
([rustup](https://rustup.rs)) either way.

On WSLg, if the window loses its connection (`Broken pipe`) after a while, run
through X11 instead: `WAYLAND_DISPLAY= cargo run --release`.

### Try the demos

Two small games made with the engine:

- [Hilltop Hop](demo/hilltop_hop/), a platformer: run and jump across a
  tilemap level, collect the gems and reach the flag. It shows one-way
  platforms, breakable bricks, particles, a gamepad, a moving platform on a
  keyframe clip, lanterns swinging on joints, a night lit by lights with
  bloom, and a HUD and a settings menu made with the game UI widgets.
- [Star Catcher](demo/star_catcher/): catch the falling stars, dodge the
  rocks.

![Hilltop Hop](docs/images/hilltop_hop.png)

- In the editor: **File → Open Project** → `demo/hilltop_hop` (or
  `demo/star_catcher`), then **▶ Play**.
- Standalone: `cargo run -p hilltop_hop` (or `-p star_catcher`).

### Make your own game

1. **File → New Project** and pick an empty folder. The project starts with
   a scene and a camera.
2. Import images, sounds and scripts with the **Import** menu, create entities
   with **➕** in the scene panel, and attach assets from an entity's context
   menu.
3. Add physics through the "Physics" entity template, or by adding attributes
   such as `has_gravity` and `collider_width` in the inspector.
4. Write a script and attach it to an entity. New projects have input
   actions such as `jump` (Space or gamepad A) and `left` / `right`; see
   **Project → Input Actions**.

   ```lua
   function update(scene_id, entity_id)
       if is_action_just_pressed("jump") then
           local jump = get_attribute(scene_id, entity_id, "jump_velocity") or -260
           set_velocity(entity_id, 0, jump)
       end
   end
   ```

5. **▶ Play** to test, then **Project → Export Game** and a platform. The
   finished game is in `<project>/export/<platform>/`: the engine's player,
   named after your game, with the game's data next to it. The editor
   exports for each platform whose player
   (`rust-2d-game-player-<platform>`, from the release) is next to it; run
   from a checkout, it builds its own platform's.

## Documentation

[docs/](docs/README.md) has a design document for every module, describing
how it works today and its known limitations. Start with
[Lua scripting](docs/scripting.md) for the script API, and [Editor](docs/editor.md)
for the editor.

## Project layout

| Path | Contents |
|---|---|
| `src/` | The engine library (`rust-2d-game-engine`) |
| `editor/` | The editor application (`rust-2d-game-editor`) |
| `player/` | The player (`rust-2d-game-player`): exported games are it, with their data |
| `demo/` | The demo games: `hilltop_hop/`, `star_catcher/` |
| `docs/` | Module documentation |
| `tests/` | Engine integration tests |

## Contributing

Contributions are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains the
setup, the checks every change must pass, and the commit conventions;
[CHANGELOG.md](CHANGELOG.md) lists what changed between releases.

Releases are made by bumping `version` in the root `Cargo.toml` and pushing a
matching `v<version>` tag; [release.yml](.github/workflows/release.yml) tests,
builds and publishes the editor and player binaries.

## Status

The engine is young and its API small. The "Known limitations" sections of
the [docs](docs/README.md) list what's missing per module.

## License and credits

Licensed under the [Apache License, Version 2.0](LICENSE). If you distribute
the engine or a game built with it, include the license and the attribution in
[NOTICE](NOTICE); the editor's Export Game command puts both next to your game.

Originally created as a university course project (ECE 1724, University of
Toronto, 2024) by [Lang Sun](https://github.com/gh0stintheshe11),
[Feiyang Fan](https://github.com/feiyangfan) and
[Frank Chen](https://github.com/frankjc2022); see the
[archived course report](docs/archive/course_report.md).

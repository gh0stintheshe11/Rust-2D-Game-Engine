# Hilltop Hop

A small platformer made with the Rust 2D Game Engine. Run and jump across a
grassy hillside and over a hill, ride a platform over a pit, collect the 15
gems, and reach the flag at the end. Pits and spikes cost a heart; with all
of them gone, the round is over. The title screen shows your best time,
which is saved between runs, and has the settings: the music's and the
sounds' volumes, playing at night, where lanterns light the way, how many
hearts a round starts with, and fullscreen; Quit leaves the game.

![Hilltop Hop](../../docs/images/hilltop_hop.png)

**Controls:** ← / → or A / D to run, Space, W or ↑ to jump (hold for a
higher jump), ↓ or S to drop through a wooden plank. A gamepad works too:
the left stick or d-pad runs and drops, (A) jumps.
Esc (or Start) returns to the title screen. In the menus, the arrow keys or
the d-pad choose a button and Enter or (A) presses it, or click it; on the
end screens, Esc or (B) also goes to the title screen. On the title
screen, Space or Start plays. M or (Y) turns the music on or off anywhere
(or click the title screen's button). In the settings, the arrow keys or the d-pad go from
one to the next, ← and → move a slider, and Esc or (B) go back (closing an
open list first). These keys and buttons are the project's input actions:
change them with Project → Input Actions in the editor.

## Running it

- **In the editor:** File → Open Project → this folder, then ▶ Play.
- **As a standalone game:** `cargo run -p hilltop_hop` from the repository,
  or Project → Build Project in the editor.

## What it shows

| Feature | Where |
|---|---|
| A tilemap level painted from one tileset: solid ground and stone, one-way wooden planks you jump up through (and drop through with down: `drop_through_platforms` in `player.lua`), and grass and flowers that don't collide | `ground` entity in the `level` scene (Tilemap section of the inspector) |
| Animated tiles: grass and flowers sway in the wind | the `ground` tilemaps' tiles 5 and 6 (their animation, below the palette) |
| A tilemap as a trigger zone: spikes, tagged `hazard`; whatever has that tag hurts (`has_tag`) | `spikes` entity (`is_sensor`, Tags), `player.lua` |
| Changing tiles from a script: bricks break when hit from below | `break_bricks` in `player.lua` (`get_tile_cell`, `get_tile`, `set_tile`) |
| Platformer movement as a character (`is_character`): the script sets the run speed and the jumps (`set_velocity` / `get_velocity`), the engine keeps the player on the ground (`is_on_floor`); coyote time, jump buffering, short hops | the `player` entity's attributes, `player.lua`, tuned by the `speed` and `jump_speed` attributes |
| A terrain (auto-tiling): the ground's grass and dirt, its slopes joining it; painting with it in the editor puts grass on top and dirt under, and the ground around fits itself to what's painted | the `ground` tilemap's Terrains (Tilemap section of the inspector, in the `level` scene) |
| Slopes: a hill near the end, a gentle rise (two tiles a step) and 45° ones, which the player, a character, walks up and down at full speed and stands on without sliding | the `ground` tilemap's tiles 16 to 21 (Tilemap section of the inspector) |
| Sprite sheet animation and mirroring | `player` entity (`frame_size`), `play_animation` and `flip_x` in `player.lua` |
| Particles: pollen in the air, and bursts of dust, brick debris, sparkles and confetti | the `pollen`, `dust`, `debris`, `sparkle` and `confetti` emitters, `emit_particles` in the scripts |
| Game UI: hearts and gem count, end screens with buttons, the title menu; buttons chosen with the keyboard or a gamepad, with a default button | `level.lua`, `title.lua` (`draw_rect`, `draw_image`, `draw_text`, `button` and its `default` option) |
| A settings menu of widgets in a layout: two sliders, two checkboxes and a dropdown, used with the mouse, the keyboard or a gamepad; each change kept at once (`save_data`) and used by the level; Fullscreen sets the window (`set_fullscreen`, `is_fullscreen`) | `settings` in `title.lua` (`ui_layout`, `label`, `slider`, `checkbox`, `dropdown`, `ui_space`, `ui_end`), `init` in `level.lua` |
| Leaving the game: the title screen's Quit button closes it (`quit`; in the editor, the game stops) | `title` in `title.lua` |
| Lights and post-processing: at night the camera's `ambient_light` darkens the level, and the lanterns, the player, the gems and the flags light it (`light_radius`, `light_color`, `light_intensity`), with bloom and a vignette; by day the lights do nothing | `night` in `level.lua`, the attributes of `main_camera` and of those entities in the `level` scene |
| Keyframe animation moving a body: a platform goes across a pit and back on a clip; it's kinematic, so it moves at the clip's speed, and the player, a character, rides it | the `platform` entity (its `clip` attribute), `assets/animations/platform.anim` (the Animation window, View → Panels) |
| Joints: lanterns hang from lamp posts on hinges, their motors holding still with little force so their swinging dies down; the player brushing past (a lantern is a trigger zone) sets one swinging | the `lantern` entities' `joint` attributes, `lantern.lua` (`on_collision`, `apply_impulse`) |
| Input actions: keyboard and gamepad controls behind names (`left`, `right`, `jump`, `down`, `menu`, `back`, `music`, `start`); the stick runs as far as it's pushed, and has to be pushed well down to drop through a plank | `project.epm` (Project → Input Actions), `read_input` in `player.lua` (`get_action_axis`, `is_action_just_pressed`), `level.lua`, `title.lua` |
| Tweens and the `on_destroy` hook: gems bob with a looping tween and sparkle as they're removed; a checkpoint's flag hops when reached | `bob.lua` (`tween`), `gem.lua` (`on_destroy`), `checkpoint.lua` (`tween` and its `on_done`) |
| Several scripts on one entity: a gem runs `bob.lua`, which makes it bob (the title screen's gems run only that), and `gem.lua`, which collects it | the `gem` entities (their scripts in the hierarchy) |
| Each entity's own variables (`self`) and calls between scripts (`send`): each checkpoint remembers being reached, and tells the player where to come back | `checkpoint.lua`, `set_checkpoint` in `player.lua` |
| Tags: the level counts its gems, the entities tagged `gem` (`find_entities`) | `init` in `level.lua`, the `gem` entities' Tags |
| Drawing in the world: "Checkpoint!" rises over a flag just reached, on a box fitted to the text (`measure_text`) | `update` in `checkpoint.lua` (`draw_text` and `draw_rect` with `world = true`) |
| A camera following the player a moment behind, held within the level (`camera_follow` with `smoothing` and `bounds`), with the sky under it, so it moves along; it shakes when the player gets hurt or breaks a brick (`camera_shake`) | `init` in `level.lua`, the `sky` entity under `main_camera` in the `level` scene, `player.lua` |
| A parallax layer: as the camera moves along the level, the hills move half as far across the screen, far behind it (`parallax` 0.5 across, 1 up and down, so they shake with the scene) | the `hills` entity's attributes in the `level` scene (the Parallax preset of the inspector) |
| Fades between the title screen and the level (`change_scene` with a transition) | `title.lua`, `level.lua` |
| Shadows: at night, the ground blocks the lanterns' and the player's light (`casts_shadow` on the `ground` tilemap): its top row of tiles is lit, the earth under it dark, and the stone blocks are lit on their side toward a lantern | the `ground` entity's attributes in the `level` scene (the Shadow caster preset of the inspector) |
| Sounds in the world: a gem's, a checkpoint's and a brick's sounds play where they are, panned to their side of the screen and quieter the farther they are from its middle (`play_sound` with `x` and `y`) | `on_destroy` in `gem.lua`, `checkpoint.lua`, `break_bricks` in `player.lua` |
| Music: each scene's track crossfades into the next (`play_music`); the level's plays on, quieter, under the end screens and back up when playing again; a Music on / off button sets the music volume group, kept between runs (`set_group_volume`, `save_data`) | `init` in `title.lua` and `level.lua`, `game.lua` |
| A global script, running for the whole game in every scene: when it starts, it applies the volumes and the window kept between runs, and M turns the music on or off wherever the player is; the title's settings call it by its name (`send("game", "apply_volumes")`) | `game.lua` (Project → Global Scripts… in the editor), `title.lua` |
| Trigger zones with collision hooks: gems, checkpoints, the goal | `gem.lua`, `checkpoint.lua`, `goal.lua` |
| State shared by scripts and kept between runs: hearts, gems, the best time | `script_state`, `save_data` / `load_data` in `goal.lua` and `title.lua` |

## Assets

All images and sounds in `assets/` were generated for this project and are
covered by the repository's license (Apache-2.0).

# Keyframe animation (`src/animation/`)

Clips are files whose tracks move an entity's attributes, and its
children's, through keyframes over time: a walk cycle made of a body's
parts (cutout animation), a door swinging open, a flashing tint, a
platform's path. Events along the way call the entity's scripts. The
editor's Animation window makes and edits clips (see
[editor.md](editor.md#animation-window)).

## Key pieces

| Item | Responsibility |
|---|---|
| `AnimationClip` | A clip: `length` (seconds), `looping`, `tracks`, `events`; read and written as JSON (`from_json`, `to_json`, `load`, `save`), checked by `check` |
| `Track` | An attribute's keyframes: `target` (whose: empty for the entity, else a child's name or a path of names, `"arm/hand"`), `attribute`, `keys` in time order; `sample(time)` its value then |
| `Keyframe` | A `time`, a `value` (`KeyValue`) and an `ease`: how the value goes from this key to the next |
| `KeyValue` | A number (Float and Integer attributes, rounded for an Integer), a vector (`[x, y]`, Vector2), a boolean or a text (String; colors blend) |
| `ClipEvent` | A `name` at a `time`, sent to the entity's scripts |
| `pose(scene, entity, clip, time)` | Put the entity and the children its tracks name where the clip has them `time` seconds in (the editor previews with it) |
| `advance_clips(scene, dt, library, resolve)` | The player: every entity with a `clip` plays it for `dt` seconds (see below) |
| `ClipLibrary` | The clip files entities play, read once and again when they change |
| `Ease`, `EASES` | Easing curves, shared with scripts' tweens |

## Clip files

A clip file (`.anim`, in `assets/animations/` for those the editor makes)
is JSON:

```json
{
  "length": 1.0,
  "looping": true,
  "tracks": [
    {"target": "arm", "attribute": "rotation", "keys": [
      {"time": 0.0, "value": -20, "ease": "sine_in_out"},
      {"time": 0.5, "value": 20, "ease": "sine_in_out"},
      {"time": 1.0, "value": -20}
    ]},
    {"attribute": "tint", "keys": [
      {"time": 0.0, "value": "#ffffff"},
      {"time": 0.1, "value": "#ff4040", "ease": "step"}
    ]}
  ],
  "events": [{"time": 0.5, "name": "step"}]
}
```

Reading one checks it: the length is from 0 to an hour, keys and events
are within it, eases are known (`step`, or a name of `EASES`: `linear`,
`quad_in`, ..., `bounce_out`), and tracks name an attribute. Keys and
events are put in time order.

A track's value before its first key is that key's, after its last key the
last key's. Between two keys it goes from the first's value to the second's
as the first key's ease says: linear without one; `step` holds the value
until the next key. Numbers and vectors go along a line (back and elastic
eases overshoot), colors (`"#rrggbb"`, `"#rrggbbaa"`) channel by channel,
alpha too; other text and booleans hold.

## Playing clips

As with sprite sheet animations (see
[render.md](render.md#sprite-sheets-and-animation)), what plays is in
attributes, so the inspector shows it and scenes, scripts and the editor
drive it alike:

| Attribute | Type | Effect |
|---|---|---|
| `clip` | String | The clip file, project-relative; empty, nothing plays |
| `clip_time` | Float | Seconds into it: made and advanced by the player; set it to 0 to start over |
| `clip_speed` | Float | How fast it plays (1 by default; 0 holds it) |
| `clip_loop` | Boolean | Whether it starts over at its end; the clip's own `looping` without it |

Every frame the game plays (after physics, with sprite sheet animations;
see [runtime.md](runtime.md#one-tick-while-playing)), `advance_clips` moves each active
entity's `clip_time` on by the frame's time times its speed and poses the
entity there: each track's value is written into its target's attribute,
converted to the attribute's type, the attribute made when the target
hasn't it. A clip that loops wraps around; one that doesn't stops at its
end. Entities whose `x` or `y` moved have their physics bodies moved there
too, as tweens do; a kinematic body (`is_kinematic`: a moving platform)
also moves at the speed the clip moves it over the next frame, so what
rests on it is carried along and `get_velocity` tells scripts how fast it
goes (see [physics.md](physics.md#moved-by-clips-and-tweens)). A loop's
end moves it toward its end, not around to its start: a path a body loops
along should end where it starts.

**Events**: the events a clip passed during the frame (those at its start
included when it starts, at most once around a loop) are sent in order to
the entity's scripts, as `on_animation_event(scene_id, entity_id, event,
clip)` in each script that has the function (see
[scripting.md](scripting.md#hooks)). A clip that doesn't loop also sends
`finished` once when it reaches its end.

Problems (a clip file that can't be read, a child a track names that isn't
there, a value of the wrong type for its attribute) are reported once each
in the console; the rest of the clip plays. Clip files are read when first
played and again when they change on disk (checked every half second while
they play), so a clip edited in the editor while the game runs changes in
it; starting the game reads them all again.

Scripts play clips with `play_clip(scene_id, entity_id, path [, {loop,
speed, restart}])` and stop them with `stop_clip(scene_id, entity_id)` (see
[scripting.md](scripting.md#bindings)).

## Known limitations

- No state machine or blending: one clip plays on an entity at a time, and
  starting another snaps to it. No skeletal animation (bones, meshes):
  cutout characters are entities with children.
- Tracks animate attributes only (not images, scripts or tilemaps), in the
  clip's own time: a clip can't change its speed or call another.
- Easing is per key, from a fixed set of curves: no bezier tangents.
- A clip moves a fixed or dynamic body by teleporting it: what rests on a
  fixed one isn't carried along (a moving platform is kinematic). Turning a
  body with `rotation` fights its physics; a body isn't given the speed of
  a clip moving the entity's parent, or of tracks moving a child.
- Events and `finished` reach the entity's own scripts only.
- Children are found by name, each frame: two children with the same name
  under one parent are ambiguous (the first is animated).

# Keyframe animation (`src/animation/`)

Clips are files whose tracks move an entity's attributes, and its
children's, through keyframes over time: a walk cycle made of a body's
parts (cutout animation), a door swinging open, a flashing tint, a
platform's path. Events along the way call the entity's scripts. State
machines (animators) choose which clip an entity plays, from its
attributes, and blend from one clip to the next. The editor's Animation
window makes and edits clips, its Animator window state machines (see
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
| `Animator` | A state machine: `states` (`AnimatorState`: a `name`, the `clip` it plays, its `speed`, whether it loops, where the editor draws it), the `start` state, `transitions` (`Transition`) and a default `blend`; read and written as JSON, checked by `check` (see [State machines](#state-machines)) |
| `Condition` | A test of an attribute, as transitions write them (`speed > 10`); `parse` reads one, `holds(entity)` tests it |
| `Animators` | The player of state machines: `advance(scene, dt, clips, resolve)` sends entities to their states, plays the clips (`advance_clips`) and blends; it keeps the animator files (read again when they change) and each entity's state (`state(entity)`) |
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

## State machines

An **animator** file (`.animator`, JSON; `assets/animations/` for those
the editor makes) names an entity's states, the clip each plays, and the
transitions between them. An entity plays the one its `animator`
attribute names (project-relative):

```json
{
  "start": "idle",
  "states": [
    {"name": "idle", "clip": "assets/animations/idle.anim"},
    {"name": "run", "clip": "assets/animations/run.anim", "speed": 1.5},
    {"name": "jump", "clip": "assets/animations/jump.anim", "loop": false}
  ],
  "transitions": [
    {"from": "idle", "to": "run", "when": ["speed > 10"], "blend": 0.15},
    {"from": "run", "to": "idle", "when": ["speed <= 10"], "blend": 0.15},
    {"from": "*", "to": "jump", "when": ["jump"], "consume": true},
    {"from": "jump", "to": "idle", "at_end": true, "blend": 0.1}
  ]
}
```

A state plays its clip through the entity's clip attributes, which the
animator sets as the entity enters it: `clip`, `clip_speed` (the state's
`speed`, 1 by default), `clip_loop` (its `loop`, the clip's own without
it), and `clip_time` taken away, so the clip starts and sends the events
at its start. A state without a clip leaves the entity as it is. The
entity's `animator_state` attribute names the state it's in.

Every frame the game plays, before the clips (see
[runtime.md](runtime.md#one-tick-while-playing)), each active entity with
an animator goes:

- **new to it**: to the state its `animator_state` names, if there's one
  by that name, else to the `start` state;
- **where a script sent it**: a script setting `animator_state` to another
  state sends the entity there, blending over the animator's `blend`
  (none by default); a state that isn't there is reported, and
  `animator_state` set back;
- **else, by a transition**: the transitions are tried in order, the
  first that can be taken is: one from its state, or from any state
  (`"*"`, not to the state it's in), whose `when` conditions all hold, and
  which, with `at_end`, waits for the state's clip to have ended (gone
  around once, for a clip that loops). At most one is taken a frame.

**Conditions** test the entity's attributes, which scripts set
(`set_attribute`) and the inspector shows: `grounded` holds for a Boolean
that's true, a number that isn't 0, text that isn't empty, `!grounded`
for the opposite; `speed > 10` compares a number (`<`, `<=`, `>`, `>=`,
`==`, `!=`); `mode == "run"` (or `mode == run`) and `grounded != true`
compare text and Booleans with `==` and `!=`. An attribute that's missing,
or of another type than the condition compares with, makes it not hold,
and is reported once. A transition that **consumes** sets the Boolean
attributes its conditions want true back to false when it's taken:
triggers, which a script sets for one transition (`jump`).

**Blending**: a transition's `blend` (seconds) blends the next state's
clip in: over that time each value its tracks move goes from the last
clip's value (which plays on meanwhile) to the new one, or, for what the
last clip didn't move, from the value it had when the blend began; held
values (tracks all of whose keys are `step`: sprite frames) change at
once. Entities whose `x` or `y` a blend moves have their bodies moved too.

Animator files are read when first played, and again when they change
(checked every half second while they play), so a state machine edited in
the editor's Animator window (see [editor.md](editor.md#animator-window))
while the game runs changes in it; an entity whose state is gone from the
file starts over. An entity with an animator plays the clips its states
say: `play_clip` on it is overridden as soon as a transition is taken.

## Known limitations

- One clip at a time per entity, but for a state machine's blend from one
  to the next: no layers, blend trees (clips mixed by a parameter, a run
  between a walk and a sprint) or additive clips. No skeletal animation
  (bones, meshes): cutout characters are entities with children.
- A state machine has no sub-state machines, and its conditions compare
  one attribute with a value: no arithmetic, `or`, or comparisons between
  attributes. A state's speed is a number, not an attribute; transitions
  can't wait for a point in a clip (only its end). Changing states sends
  no event of its own.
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

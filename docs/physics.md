# Physics (`src/physics/`)

A wrapper around [rapier2d](https://crates.io/crates/rapier2d) that mirrors
scene entities into a physics world (rigid bodies + colliders), steps it at a
fixed timestep, and writes positions and rotations back into the entities.

Coordinates are screen-space pixels with **+Y pointing down**; the default
gravity `(0, 50)` pulls entities down the screen.

## Bodies and entities

`PhysicsEngine::add_entity(&Entity)` builds a body from the attributes of a
top-level entity, read by name; `add_scene_entity(&Scene, &Entity)` (which
`load_scene` uses) places a child where its parents take it (see
[Children](#children)). An inactive entity's body is built disabled:
`set_enabled(entity_id, enabled)` enables and disables it as the entity is
activated and set aside (`is_enabled` reads it). A disabled body neither
moves nor collides, as if it were gone; its colliders draw no outlines and
no query finds them.

| Attribute | Type | Default | Effect |
|---|---|---|---|
| `has_gravity` / `has_collision` / `creates_gravity` | Boolean | — | An entity takes part only if it has at least one of these |
| `is_movable` | Boolean | false | Dynamic body; otherwise fixed |
| `is_kinematic` | Boolean | false | Kinematic body, moved only by `set_velocity`, or by clips and tweens (see [Moved by clips and tweens](#moved-by-clips-and-tweens)); never sleeps |
| `is_character` | Boolean | false | A character: walks and jumps, moved by its velocity and gravity, standing on the ground (see [Characters](#characters)); `is_movable` and `is_kinematic` don't apply |
| `max_slope` | Float (degrees) | 50 | A character's steepest slope to walk up and stand on (`DEFAULT_MAX_SLOPE`) |
| `step_height` | Float | 0 | How high a step a character walks up |
| `ground_snap` | Float | a quarter of its height | How far below its feet a walking character follows the ground (`DEFAULT_GROUND_SNAP`) |
| `has_gravity` | Boolean | false | Affected by global gravity and gravity fields |
| `gravity_scale` | Float | 1.0 | Multiplier on global gravity |
| `has_collision` | Boolean | true | Attach a collider |
| `can_rotate` | Boolean | false | Dynamic bodies may rotate; their angle is written to `rotation` |
| `rotation` | Float (degrees) | 0 | Initial angle |
| `collider_width` / `collider_height` | Float | sprite size | Body size; otherwise the first image's pixel size (one frame's, for a sprite sheet with `frame_size`) times `scale`: the entity's size, `scene::entity_size` |
| `collider_shape` | String | `"rectangle"` | `"circle"` fits a circle inside the body size; `"rounded"` rounds the rectangle's corners by a quarter of its shorter side (`ROUNDED_CORNER_FRACTION`), so it glides over edges and onto slopes more smoothly: for characters |
| `density` / `friction` / `restitution` | Float | 1.0 / 0.5 / 0.0 | Collider material |
| `is_sensor` | Boolean | false | A trigger zone: reports overlaps without pushing anything (see below) |
| `collision_layer` | Integer | 1 | The collider's layer, 1 to 32 |
| `collides_with` | String | every layer | Layers the collider interacts with, e.g. `"1,3"`; empty means every layer |
| `creates_gravity` | Boolean | false | Attract `has_gravity` bodies (see below) |
| `gravity_strength` | Float | 500000 | Field strength: acceleration is `strength / distance²` px/s² |

Re-adding an entity replaces its body. Dynamic bodies without a collider get a
mass of 1 so gravity and forces still act on them.

### Origin convention

An entity's `x`/`y` is the **top-left corner** of its sprite (what the
renderer and the editor use), in the world for a top-level entity. The rigid
body's origin is the **center** of the body size, and the collider is
centered on it, so bodies rotate around the sprite center exactly like the
renderer rotates sprites. Write-back converts back: `x = center.x - width /
2`, `y = center.y - height / 2`.

### Children

A child's body is made where the scene puts it in the world (see
[scene.md](scene.md#parents-and-children)), and is enabled while the entity
and its parents are active. What it does depends on its kind:

- A **fixed or kinematic** child, or a tilemap under a parent, is
  **carried**: it gets a position-based kinematic body which, before every
  step, is given the place its parents take it to, and reaches it during
  the step, pushing what's in the way like any moving body (a platform on
  a moving ship carries the player). A kinematic child moves at its own
  velocity relative to its parent (`set_velocity` / `set_angular_velocity`
  set it, `get_velocity` / `get_angular_velocity` read it), its `x`/`y` and
  `rotation` changing; a fixed one doesn't move by itself. A carried
  tilemap doesn't turn.
- A **dynamic** child moves on its own, in the world: its parent moving
  doesn't take it along (a crate falling off a moving cart). After every
  step its `x`/`y` (and `rotation`, when it turns) are written relative to
  its parent, once its parent's are.

`refresh_bodies(scene, ids)` brings bodies up to date after their entities
changed parents or were activated or set aside: each enabled as the scene
says, and made again, where it is and keeping its velocity, when it starts
or stops being carried.

```mermaid
graph TD
    A["Scene entities (attributes)"] -->|"load_scene / add_entity"| B["rapier PhysicsWorld"]
    C["step(&mut Scene)"] --> D["Drop bodies whose entity is gone"]
    D --> E["Apply impulses from apply_force / apply_torque"]
    E --> K["Carried bodies: where their parents take them"]
    K --> M["Characters: where they walk, fall or jump to"]
    M --> F["Gravity fields"]
    F --> G["rapier step"]
    G --> H["Write x / y / position / rotation back"]
```

### Moved by clips and tweens

Keyframe clips and scripts' tweens move entities by their `x` and `y`, and
move their bodies there with `drive(driver, entity, (x, y), velocity)`
(`Driver::Clips`, `Driver::Tweens`). A **kinematic** body (moving
platforms) is teleported there and moves on at `velocity`, the speed the
clip or tween moves it at, worked out a frame ahead from its keys or its
ease: during the next steps it goes where the clip or tween takes it next,
what rests on it is carried along by friction, and `get_velocity` says how
fast it goes, so a script's character standing on it can move along too.
When a driver's round ends (`end_drive`, after each frame's clips and each
frame's tweens), the kinematic bodies it set moving and no longer moves (a
clip stopped, a tween ended or cancelled) stop, along the axes it moved
them. A carried body follows the scene as always, reaching the new place
during the next step. Fixed and dynamic bodies are only teleported:
what rests on a fixed body doesn't move with it, so make a moving platform
kinematic.

## Per-frame use

The runtime calls, every rendered frame:

1. `begin_frame(frame_dt)` — records the real frame duration.
2. Scripts run; `apply_force` / `apply_torque` accumulate **impulses**
   (`force × frame_dt`), so a force applied every frame has the same effect at
   30, 60 or 144 fps, and a force applied in one frame is never lost.
3. `step(&mut Scene)` zero or more times (fixed timestep, default 1/60 s).
   Each step applies the pending impulses, gives carried bodies their
   places, moves characters, applies gravity fields, simulates, and writes
   the results into the scene. Fixed and carried bodies are not written
   back.

`cleanup()` removes every body and restores the default gravity, so changes a
script made with `set_gravity` don't carry over into the next Play.

## Trigger zones and collision layers

A **sensor** (`is_sensor = true`) is a trigger zone: other colliders pass
through it, and the overlap is reported like a contact, by
`get_colliding_entities` and by the scripts' `on_collision` /
`on_collision_end` hooks. Sensors notice every kind of body, fixed and
kinematic ones included, and a movable sensor still moves and falls (a coin
dropping from a broken box). Debug outlines draw sensors in green.

**Collision layers** decide which colliders interact at all. Every collider is
on one layer (`collision_layer`, default 1) and lists the layers it interacts
with (`collides_with`, default all). Two colliders touch, or overlap when one
is a sensor, only if each one's layer is in the other's list. Invalid values
are reported in the console and replaced by the defaults.

For example, with the player on layer 2 and bullets on layer 3 with
`collides_with = "1"`, bullets hit walls and enemies (layer 1) but pass
through the player and each other.

## Tilemaps

An entity with a tilemap (see [scene.md](scene.md#tilemaps)) gets a fixed
body with its origin at the entity's `x`/`y`, the top-left corner of cell
(0, 0); `is_movable`, `is_kinematic`, `rotation` and the collider size
attributes don't apply. With `has_collision`, the cells with a tile collide
as their tile's `TileCollision` says:

- **Solid** (the default) cells form one **voxel collider**, which keeps
  bodies sliding along a row of tiles from catching on the edges between
  them (with a box per tile they would).
- **Slopes** are solid below a line across their cell: 45° ones
  (`SlopeUpRight`, `SlopeUpLeft`) and gentle ones, a cell high over two
  cells, as a lower and an upper half (`GentleUpRightLow`,
  `GentleUpRightHigh`, and the left-rising pair); `TileCollision::shape`
  gives each one's polygon. A voxel can only be a square, so a map with
  slopes has its solid cells and its slopes in one **compound** collider of
  convex polygons instead, with parry's `FIX_INTERNAL_EDGES`: the edges two
  parts share are inside the shape, and contacts are clamped to its
  outline, so bodies slide across parts as along voxels. Squares are
  polygons there too: parry leaves cuboids against cuboids unclamped. A
  slope and the solid square on its high side are one part (a hilltop):
  as two, the side they'd share would be inside the shape yet open at its
  top, where contacts would push what passes over the corner.
- **One-way** cells form a second voxel collider, flagged for the
  `OneWayPlatforms` physics hook. It keeps a contact only when its normal
  points within 45° of straight up out of the platform, so bodies land on
  it, jump up through it from below and move through it sideways. Rapier's
  `update_as_oneway_platform` keeps a contact refused while the body still
  penetrates, so a body halfway through isn't popped on top. A refused
  contact isn't reported: a body passing through isn't colliding with the
  tilemap. `drop_through_platforms(entity)` lets a body fall through the
  one-way tiles it stands on (pressing down, in a platformer): they refuse
  its contacts until it has no contact point with any of them, and its
  contacts start out refused, so it isn't popped back on top.
- **Passable** cells don't collide (decoration).

The entity's material, `is_sensor` and collision layers apply to both
colliders; a sensor tilemap's one-way cells are part of the zone like its
solid ones, and so are its slopes. Contacts report the tilemap entity, and
raycasts hit it.

`update_tilemap_cells(entity, cells)` brings the colliders up to date after
the tiles of some cells changed (scripts' `set_tile`, `fill_tiles` and
`flood_fill_tiles` call it): only those cells' voxels change
(`Voxels::set_voxel`, which also updates their neighbours' faces, so bodies
still slide along smoothly), and the body keeps a count of each collider's
voxels, removing a collider left without any. Tilemap colliders have no
density: the body is fixed, so its mass doesn't matter, and rapier would
otherwise work it out again, through every tile, after each change. A
change costs about 0.3 µs, including the next step, on a map of any size
(rebuilding took 90 µs for Hilltop Hop's 1,870 tiles and 4.7 ms for 100,000).
When a kind of tile the map had no collider for appears (its first one-way
tile, say), it rebuilds instead. A map with slopes makes its compound again
whole, in the collider it has (`Collider::set_shape`: contacts and
collision events go on), which costs about 1.2 µs per tile of the map:
0.57 ms for Hilltop Hop's level of 455 tiles, against 0.1 µs with voxels;
loading that level takes 1.1 ms instead of 0.08 ms, and a physics step the
same. A map's first slope makes its solid collider a compound, its last one
voxels again. Bodies touching the map within a tile of the changed cells
wake up, so none stays floating where a tile was removed.

`update_tilemap(entity)` rebuilds a tilemap's colliders whole, after how its
tiles collide changed, and wakes the bodies that touched them.
Debug outlines draw a square per solid tile, its polygon per slope
(`ColliderShape::Slope`) and the top edge of each one-way tile.

A dynamic body pushed sideways into the foot of a slope goes up it, lifted
by the slope's contact, and with gravity it runs off the top of a slope
going down, as it would off a ramp. A character follows the ground instead
(see [Characters](#characters)).

## Characters

A **character** (`is_character`, the inspector's "Character" preset) is a
body that walks and jumps: the player of a platformer, an enemy pacing a
ledge, a top-down hero. Its script sets its velocity (`set_velocity`), and
before every step `move_character` (`character.rs`) moves it through the
world by that velocity, gravity adding to it while it's in the air
(`has_gravity`, `gravity_scale`):

```lua
-- A platformer's player: runs, and jumps from the ground
function update(scene_id, entity_id)
    local _, vy = get_velocity(entity_id)
    if is_on_floor(entity_id) and is_action_just_pressed("jump") then
        vy = -600
    end
    set_velocity(entity_id, get_action_axis("left", "right") * 220, vy)
end
```

- **What it runs into** stops it: walls, ceilings, the ground, other
  characters and bodies. It slides along them, and the part of its
  velocity going into them goes: the ground stops its fall, a ceiling its
  rise, a wall its run (only that: running into a slope too steep to walk
  up doesn't send it up the slope).
- **Walking** (on the ground and not jumping off it, with gravity): it
  goes along the ground at its horizontal speed, up and down slopes up to
  its `max_slope` as fast as on the flat, follows the ground down to its
  `ground_snap` below its feet (down a slope, a step, over the top of a
  slope it went up) and stands on slopes without sliding down. It's lifted
  off the ground by a pixel before it moves along it and put back after: a
  move grazing the ground would meet the corners where tiles meet. Stopped
  by a wall, it tries again from up to `step_height` higher and keeps that
  if it got further: it walks up steps that low.
- It rides the **kinematic body** it stands on (a moving platform), going
  where it goes, as far as nothing else is in the way.
- **One-way platforms** hold it only when its feet come down onto them from
  above: it jumps up through them and walks through them sideways. A box
  across its feet lands it on them, from where its feet were, skipping the
  platforms they're inside of. `drop_through_platforms` lets it fall
  through the ones it stands on, as for any body.
- It **pushes** the dynamic bodies it runs into (rapier's
  `solve_character_collision_impulses`, by its collider's mass), and it
  touches what's around it like any body: its collider notices fixed and
  kinematic bodies too, so `on_collision` hooks, `get_colliding_entities`
  and trigger zones see it.
- `character_state(entity)` says what it touched in the last step, a
  `CharacterState`: the ground under its feet (`floor`), a wall it ran into
  and a ceiling it hit, each a `Touch` (the entity, and its surface's
  normal there, pointing out of it). The ground is found by rays down from
  the middle and the corners of its feet (a shape's normal can be a
  corner's where two tiles meet), within a pixel and a half. Scripts read
  them with `is_on_floor`, `is_on_wall`, `is_on_ceiling`, `get_floor` and
  `get_wall`.
- `get_velocity` gives the velocity it moves at; `apply_force` and
  `apply_impulse` change it by the impulse over its mass (a knock-back);
  `set_gravity_scale` its gravity. Teleported (`set_position`, a clip), it
  touches nothing until its next step.

Its body is a position-based kinematic body, which reaches the place
worked out for it during the step. It moves with rapier's kinematic
character controller (`KinematicCharacterController::move_shape`), which
casts its shape along the way and slides it along what it meets, as its
collider grown by its skin: it keeps half a pixel from what it touches, as
parry's casts against voxels (tilemaps) don't keep a gap. Rapier's 2D
controller measures slopes by a signed angle, which makes a wall facing
left ground to it: its slope handling is turned off (it slides along
everything), and the engine tells ground from walls by their normals.
With the script setting its velocity every frame, a character costs about
4 µs a frame (the benchmark's `characters` scenario: 200 walking a tilemap
with slopes take 0.8 ms).

## Raycasts

`raycast(from, to, exclude)` returns the first collider the segment from
`from` to `to` hits as a `RayHit` (`entity_id`, world `point`, `distance`
from `from`, and the surface's `normal`, pointing out of it), or `None`.
Sensors are ignored, and so is the body of `exclude`: pass the entity
casting the ray, which a ray starting inside it would hit at distance 0. A
ray that starts inside a collider has no surface to hit: its normal is
`(0, 0)`. Queries see the colliders as of the last `step`, so a body added
since isn't found yet.

`query_point(point, options)`, `query_rect(min, size, options)` and
`query_circle(center, radius, options)` return the entities whose colliders
contain the point or overlap the shape (rapier's `intersect_point` and
`intersect_shape`), each once (a tilemap has two colliders), nearest first:
by the distance from the point or the shape's middle to their body's
position. `QueryOptions` leaves out trigger zones unless `sensors`, and the
body of `exclude`. A size or radius that isn't positive finds nothing.

## Gravity fields

Every `creates_gravity` entity attracts every dynamic `has_gravity` body
towards its body center (or where it is in the world if it has no body) with acceleration
`gravity_strength / distance²`, independent of the attracted body's mass.
Distances below 10 px count as 10 px.

## Joints

A **joint** holds an entity's body to another's, or to a fixed point in the
world (`joints.rs`): a **hinge** turns around a point (doors, wheels,
pendulums), a **slider** moves along a direction without turning (lifts,
pistons), a **rope** is never longer than its length, a **spring** pulls
back toward its length, bouncing, and a **weld** glues the bodies where they
are. An entity's attributes make one when the scene starts (`load_scene`)
or the entity is spawned:

| Attribute | Type | Default | Meaning |
|---|---|---|---|
| `joint` | String | | `"hinge"`, `"slider"`, `"rope"`, `"spring"` or `"weld"` |
| `joint_to` | String | `""` | The entity it's joined to, by name; empty: the world |
| `joint_x`, `joint_y` | Float | its middle | Where the joint is on the entity, from its top-left corner as if it weren't turned |
| `joint_to_x`, `joint_to_y` | Float | 0 | A rope's or a spring's other end, from this end along the world's axes; the other kinds' ends meet |
| `joint_length` | Float | as placed | A rope's longest length, a spring's rest length |
| `joint_min`, `joint_max` | Float | none | How far a hinge turns (degrees) or a slider moves from where it starts; either can be left out |
| `joint_angle` | Float | 0 | A slider's direction: 0 to the right, 90 down |
| `joint_motor_speed` | Float | none | A motor turning a hinge (degrees per second) or moving a slider (units per second); 0 holds it |
| `joint_motor_force` | Float | unlimited | The most torque or force the motor uses |
| `joint_stiffness`, `joint_damping` | Float | 40, 2 | A spring's pull per unit stretched and its calming, whatever the bodies weigh |
| `joint_collide` | Bool | false | Whether the joined bodies collide with each other |

Angles turn clockwise on screen, like `rotation`. A joint is made where the
bodies are placed: a hinge starts at 0°, a weld keeps the bodies turned as
they are, the other end of a rope or a spring is fixed to the other body
(or the world) where `joint_to_x`/`joint_to_y` put it, and their length is
the distance between their ends unless `joint_length` says otherwise.
`joint_to` is looked up above the entity first (its parent, theirs), then
among the entities under its topmost parent, then in the whole scene, never
the entity itself: the copies of a prefab, its wheels hinged to its "cart",
join among themselves. Joints that can't be made (an unknown kind, no
entity of that name, one without a body, numbers that aren't finite) are
reported in the console once and left out.

A motor drives its joint toward its speed within a few steps, as far as its
force allows: forces are in the physics' units, where a body's mass is its
area times its `density`, so a 32 × 32 wheel needs a torque of about 10⁶
to speed up by a turn per second squared. Under a load it falls behind by
about the load's acceleration divided by 1000 (a lift against a gravity of
1500 by 1.5 units per second).

`add_joint(entity, other, &JointSpec)` makes one from code (`JointSpec`
holds the settings above; `None` joins to the world) and returns its id;
`remove_joint`, `set_joint_motor`, `entity_joint` (the joint an entity's
attributes made), `joint_ends` (its two ends in the world) and
`joint_outlines` (every joint, for debug drawing) go with it, and scripts
have them too. Joints to the world hold to one fixed body without colliders,
which `rigid_body_count` doesn't count. A body's joints go with it: removing
the body removes them, and `refresh_bodies` makes those of the attributes
again. `planned_joint(scene, entity)` gives where an entity's joint goes as
the scene is laid out, for the editor.

## Public API

- **Lifecycle**: `new`, `add_entity`, `add_scene_entity`, `remove_entity`,
  `load_scene`, `refresh_bodies`, `begin_frame`, `step`, `cleanup`,
  `update_tilemap_cells`, `update_tilemap`
- **World**: `set_gravity` / `get_gravity`, `set_time_step` / `get_time_step`
- **Bodies**: `get_velocity` / `set_velocity`, `apply_force`, `apply_impulse`,
  `set_position` (teleport to a top-left corner in the world, keeps
  velocity), `drive` / `end_drive` (moved by clips and tweens, see
  [above](#moved-by-clips-and-tweens)), `body_center` (the body's
  position: its collider's middle, which the camera follows), `get_angular_velocity` /
  `set_angular_velocity`, `apply_torque`, `set_gravity_scale` (a body's,
  while playing: its attribute stays), `drop_through_platforms` (whether
  the body falls through any), `character_state` (what a character
  touched, see [Characters](#characters))
- **Joints**: `add_joint`, `remove_joint`, `set_joint_motor`,
  `entity_joint`, `joint_ends`, `joint_outlines`, `connect_joints` (the
  joints of entities' attributes, for entities added together, like spawned
  copies); `planned_joint` and `joint_target` free functions
- **Queries**: `get_colliding_entities` (entities currently touching, or
  overlapping when either is a sensor), `raycast`, `query_point`,
  `query_rect`, `query_circle`, `set_enabled` / `is_enabled`, `collider_outlines` (debug
  drawing), `has_rigid_body`, `has_collider`,
  `is_empty`, `rigid_body_count`

Vectors are `(f32, f32)` tuples; rapier types don't appear in the API.

```rust
let mut physics = PhysicsEngine::new();
physics.load_scene(&scene);

// every frame
physics.begin_frame(frame_dt);
physics.apply_force(player_id, (0.0, -300.0));
physics.step(&mut scene); // as many times as the fixed timestep requires

let touching = physics.get_colliding_entities(player_id);
```

## Known limitations

- Attributes are read by name with linear lookups when a body is created and
  when results are written back.
- Gravity fields are O(sources × bodies) per step.
- Continuous collision detection settings and shape casts are not exposed;
  raycasts can exclude one entity only.
- An entity's attributes make one joint; more come from scripts
  (`add_joint`). Joints hold bodies, not tilemaps' single tiles; a body made
  again by `add_entity_to_physics_engine` loses its joints, and joints made
  by scripts aren't made again when bodies are. Rapier's joints stretch a
  little under heavy loads and long chains sag (impulse joints, solved a
  few times a step), and joint settings can't change while playing except
  a motor's (`set_joint_motor`).
- `raycast` doesn't see bodies added since the last `step`.
- Changing how a tile of the tileset collides (`set_tile_collision`), or a
  tilemap's first tile of a kind, rebuilds its colliders whole, and on a map
  with slopes any change of tiles rebuilds its solid collider (about 1.2 µs
  per tile of the map).
- Where a slope starts on flat ground, a body pushed sideways into it goes
  into it by up to three frames' way before its contact lifts it (a rounded
  one, half that); and within 2 px of a slope's corners, contacts can push
  a body back for a frame (parry clamps their normals to the faces around
  the corner). Characters don't meet either (see
  [Characters](#characters)).
- Slopes rise a cell over one or two cells; there are no steeper ones, nor
  slopes under ceilings.
- One-way tiles only face up, and raycasts hit them from every side.
- `load_scene` adds only a scene's local entities; shared entities are
  ignored.
- Changing a physics attribute while playing has no effect until the entity is
  re-added (`add_entity_to_physics_engine` in scripts); `set_gravity_scale`
  changes a body's gravity while it plays.
- A carried body goes where its parents were before the step: under a
  parent that's a moving body itself, it trails it by a step (1/60 s).
- A dynamic child isn't taken along by its parent, even when the parent is
  teleported; a joint holds it to its parent (see [Joints](#joints)).
- Characters stand on what's below them (+y), whichever way gravity pulls,
  and don't turn. Gravity fields don't pull them and joints don't hold
  them. The kinematic body a character rides takes it along by its
  velocity, not its turning. Characters moving in the same step don't see
  where the others go, and a character standing on a dynamic body doesn't
  move with it. `is_on_floor` and the rest tell the last step's: a frame
  without a step keeps them.

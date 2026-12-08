# Scene (`src/scene/`)

The engine's data model. It is **not** an archetype/columnar ECS: there are no
component tables or systems. A `SceneManager` owns `Scene`s, a `Scene` owns
`Entity`s, and an `Entity` is a bag of named, typed `Attribute`s plus lists of
resource paths (images, sounds, scripts). Engine systems recognize entities
by the attributes they carry (physics reads `has_gravity`, the renderer reads
`x`/`y`/`z`, …). An entity can be put under another, its **parent** (see
[below](#parents-and-children)). An entity is **visible** (drawn) and
**active** (taking part in the game) unless set otherwise, and carries
**tags**, labels scripts find entities by (`"enemy"`): 1 to `MAX_TAG_CHARS`
(64) characters, without commas or spaces around them. A hidden entity still
plays; an inactive one is set aside: it isn't drawn, its physics body is
disabled, its scripts' hooks don't run and its animations and emitters stand
still. Systems ask `Scene::is_visible` and `Scene::is_active` rather than
reading the fields: an entity is also hidden or inactive while its parent
is. Scene files leave out `visible` and `active` while true, `tags` while
empty and `parent` for top-level entities.

Everything serializes with serde; `IndexMap`s keep a
deterministic order in memory and on disk. An entity's scripts are stored as
a list, `"scripts"`; scene files from before entities could run several have
`"script"` (a path, or null) instead, which reads as a list of it.

```mermaid
graph TD
    SM[SceneManager] -->|owns| SC[Scene]
    SM -->|owns| SH[Shared entities]
    SC -->|owns| E[Entity]
    SC -.->|refs by id| SH
    E --> A["Attributes (name → typed value)"]
    E --> R["Resource paths (images, sounds, scripts)"]
    E -.->|parent| E
```

## Types

| Type | Responsibility |
|---|---|
| `SceneManager` | Scenes (keyed by their id), cross-scene shared entities, the active scene |
| `Scene` | Entities and shared-entity references; creates a `main_camera` entity on construction (`default_camera`) |
| `Entity` | `id`, `name`, `attributes`, `images`, `sounds`, `scripts` (run in order, each as an instance of its own; see [scripting.md](scripting.md#instances-and-self)), `visible`, `active`, `tags`, `parent` (see below), `tilemap`, `prefab` |
| `PrefabLink` | An entity's link to the template it's an instance of, in the editor: the template's `scene` and `entity`, whether it's the instance's `root`, and its `overrides` (what it keeps its own: attributes by name, `name`, `images`, `sounds`, `scripts`, `tags`, `tilemap`, `visible`, `active`). Scene files store it as `"prefab"` when set; the game ignores it (see [editor.md](editor.md#prefab-instances)) |
| `WorldTransform` | Where an entity is in the world, or its own transform relative to its parent: `x`, `y`, `rotation` (degrees), `z` |
| `ParentCache` | Parents worked out once, for a pass over many entities |
| `Attribute` | `{id, name, data_type, value}` |
| `AttributeType` / `AttributeValue` | `Integer(i32)`, `Float(f32)`, `String`, `Boolean(bool)`, `Vector2(f32, f32)` |
| `PhysicsProperties` | Settings for `Entity::new_physical` / `Scene::create_physical_entity` |
| `PHYSICS_ATTRIBUTES` | The editor's "Physics" template (also used by the `create_physical_entity` script binding); `Entity::add_physics_attributes` applies it |

Entities are specialized only by attributes:

- Every entity has `x`, `y` (the sprite's top-left corner) and `z` (draw
  order) Float attributes, which can't be deleted or renamed.
- Cameras (`Entity::new_camera`) add `width`, `height`, `zoom`, `rotation`
  and `is_camera`. While `is_camera` is true these can't be deleted, and
  `is_camera` can't be modified.
- Physical entities add the physics attributes described in
  [physics.md](physics.md).
- Sprites read optional attributes such as `scale`, `flip_x` or `opacity`
  (see [render.md](render.md)).

Typed getters (`get_bool`, `get_float`, `get_string`, `get_vector2`) read such
optional attributes, returning `None` when one is missing or has another type;
`set_or_create_attribute` sets one, creating it if needed. They look attributes
up with `attribute(name)`, which, unlike `get_attribute_by_name`, builds no
error message for a missing attribute: engine systems check optional
attributes of every entity every frame.

**Attribute presets** (`attribute_presets()`, in `archetype.rs` next to the
Physics template) are named sets of such attributes that turn on a feature,
with working default values: a trigger zone, collision layers, a sprite sheet
animation, a tint, a particle emitter, a light, … Each has a group
("Physics", "Sprite", "Animation", "Effects", or "Camera" for the scene
camera's lighting and post-processing), a name and a one-line
description. `Entity::apply_preset` adds the preset's
attributes the entity lacks (existing ones keep their values) and returns how
many it added; `has_preset` tells whether the entity has them all. The editor
lists them in the inspector's Add Feature menu.

## Parents and children

An entity can be put under another of its scene, its **parent**
(`Entity::parent`). Its `x`, `y`, `rotation` and `z` are then relative to
its parent's: it moves, turns and is drawn along with it, and it's active
and visible only while its parent is. Entities nest at most
`MAX_HIERARCHY_DEPTH` (64) deep.

- `world_transform(id)` / `world_transform_of(entity)` give where an entity
  is in the world, a `WorldTransform`; `WorldTransform::local(entity)` is
  its own. Positions and z add up. Under a turned parent, a child's middle
  turns around its parent's middle, so it stays where it is on its parent.
  An entity's middle is its top-left corner plus half its size,
  `entity_size(entity)`: its `collider_width` × `collider_height`, or else
  its first image's size (one frame's, for a sprite sheet) times `scale`;
  sizes are only looked up under a turned parent, the image's from its
  header the first time (`image_size`; `forget_image_sizes` clears them,
  which the runtime does when a game starts). `local_transform_for` undoes
  it, and `set_world_position(id, x, y)` places an entity in the world
  through its own `x`/`y`.
- `set_parent(child, parent)` puts an entity under another (`None`:
  top-level) where it is in the world: its own transform changes.
  `attach(child, parent)` keeps its own transform, so it goes to its new
  parent's place (a new child at 0, 0 sits where its parent is). Both
  refuse what `check_parent` refuses: the entity itself, an entity under
  it, or nesting too deep.
- `parent(entity)`, `children(id)` (in the scene's order), `subtree(id)`
  (the entity, then everything under it), `subtree_entities(id)` (clones),
  `is_ancestor(ancestor, id)`, `depth(entity)`.
- `delete_entity` deletes everything under the entity too, and refuses an
  entity the default camera is under (`check_deletable`).
- `copy_subtree(id)` copies an entity and everything under it with new ids,
  the copy under the same parent; `with_new_ids` renews the ids of any such
  list, parents among them followed. `insert_subtree` adds one, after the
  parent's other children (at the end for a top-level one).
  `detached_subtree_entities(id)` lists an entity and everything under it
  (clones) with the entity made top-level where it is in the world, as
  `set_parent(id, None)` would make it: what the editor's clipboard holds.

The scene keeps each subtree together, parents first, in its order:
`set_parent` and `attach` move an entity's subtree after its new parent's,
and `repair_hierarchy` restores the order after fixing what a hand-edited
file may get wrong (a parent that isn't in the scene, the entity itself, a
loop of parents, nesting too deep: the entity becomes top-level; the
project loader reports what it fixed). So children are drawn over their
parent at the same `z`, and run their scripts after it.

A pass over many entities (drawing a scene) works each parent out once with
a `ParentCache`: `world_transform_cached` and `is_visible_cached`.

## Tilemaps

An entity can carry a **tilemap** (`Entity::tilemap`, a boxed `Tilemap`, so
entities without one stay small) instead of a sprite: a grid of tiles drawn
from one **tileset** image, which is cut into `tile_size` cells numbered from
0 left to right, then top to bottom (like a sprite sheet). Cell (0, 0) has its
top-left corner at the entity's `x`/`y`; columns grow to the right and rows
downwards, and cells can have negative coordinates.

- `get(column, row)` and `set(column, row, Some(tile) | None)`; the grid grows
  to include every cell that gets a tile, up to `MAX_TILEMAP_SIDE` (1024)
  columns and rows. Columns and rows go from `-MAX_TILEMAP_COORDINATE` to
  `MAX_TILEMAP_COORDINATE` (1,048,576): farther out, world positions lose
  precision and physics' voxel coordinates would overflow. `set` reports
  whether the cell changed, and refuses cells it can't add; scene files with
  cells out of range fail to load.
- `fill_rect(columns, rows, tile)` puts a tile (or with `None`, nothing) in
  every cell of a rectangle, given as its columns' and rows' ranges (both
  inclusive, either way round); a rectangle the grid can't take changes
  nothing. `flood_fill(column, row, tile)` is a paint bucket: the cell and
  every cell connected to it through sides (not corners) that holds what it
  holds, within `bounds()`; a cell beyond them fills nothing. Both return the
  cells that changed, for the physics engine to update just those.
  `fill_rect_with` and `flood_fill_with` take a function giving each cell's
  tile instead (a pattern: the editor's stamps, repeated).
- `tiles()` iterates the cells with tiles, `tiles_in(columns, rows)` those of a
  range of cells (what's visible), `tile_count()` counts them,
  `tile_count_bound()` is an upper bound that costs nothing to compute (the
  grid's size), and `cell_at(map_position, world)` gives the cell containing
  a world position.
- `bounds()` is the area with tiles; `grid_bounds()`, the grid the map has
  grown to, costs nothing to compute.
- `tile_collision(tile)` and `set_tile_collision(tile, collision)`: how the
  cells with a tile of the tileset collide, a `TileCollision`: `Solid` (the
  default), `OneWay` (a platform, solid only from above), `Passable`
  (decoration), or a slope, solid below a line across its cell: 45°
  (`SlopeUpRight`, `SlopeUpLeft`) or gentle, rising a cell over two cells as
  a lower and an upper half (`GentleUpRightLow` then `GentleUpRightHigh`;
  `GentleUpLeftHigh` then `GentleUpLeftLow`). `TileCollision::ALL` lists the
  kinds, `shape()` gives a kind's solid part as a convex polygon in its
  cell's units, `surface()` a slope's line, and `is_slope()` tells slopes.
- `tile_animation(tile)` and `set_tile_animation(tile, Some(animation) |
  None)`: a tile of the tileset shown as other tiles in turn, a
  `TileAnimation` of frames (tile numbers, at most
  `MAX_TILE_ANIMATION_FRAMES`) and a speed in frames per second (water,
  torches, grass in the wind). Cells keep the tile, which decides how they
  collide and what scripts read; `shown_tile(tile, seconds)` is the tile
  drawn, and `tile_animations()` lists the animated tiles.

### Terrains

A **terrain** (auto-tiling) is a set of the tileset's tiles that fit
together, like ground with its edges and corners, each with the neighbors it
connects to: the cells around it, of its eight, into which its ground goes
on (`TerrainTile::Fits(TileNeighbors)`, `UP` to `UP_LEFT` clockwise; rows
grow downwards). Tiles can also **join** a terrain (`TerrainTile::Joins`):
they count as the terrain for the cells around them, but painting never
puts them in a cell or changes them, like slopes placed by hand on a hill of
the terrain, under which the ground stays dirt. A tile is one terrain's at
most. Painting a cell with a terrain gives it the terrain's tile that best
fits the cells around it holding the terrain, and fits theirs again:

- `terrains()`, `terrain_index(name)`, `add_terrain(name)` (a name that
  isn't blank, at most `MAX_TERRAIN_NAME_LENGTH` characters and another
  terrain's; at most `MAX_TERRAINS` per tilemap), `rename_terrain` and
  `remove_terrain` (the cells keep their tiles, the terrains after it move
  up).
- `set_terrain_tile(terrain, tile, Some(kind) | None)` puts a tile in a
  terrain, fitting some neighbors or joining it (taking it out of any other
  terrain), or takes it out; `tile_terrain(tile)` gives its terrain and how
  it's in it, `Terrain::tile` and `Terrain::tiles` too. A terrain needs a
  tile that fits to be painted (`Terrain::first_fitting_tile`).
- `paint_terrain(cells, Some(terrain) | None)` paints the cells with the
  terrain, or empties them, then fits the terrain tiles of these cells and
  of those around them; `fill_rect_terrain` and `flood_fill_terrain` do it
  for a rectangle and for the cells connected to one holding the same terrain
  (or, outside any terrain, the same tile). They return every cell that
  changed, the neighbors fitted again included. A cell holding a tile
  that joins a terrain keeps it, painted with the terrain or fitted;
  emptying or painting another terrain replaces it. Painting costs about 2 µs
  for a cell and 0.2 µs per cell of a large area (2.3 ms for 100 × 100), and
  holds about 5 bytes per cell of the area while it runs.
- `Terrain::best_tile(neighbors, current)` is the choice: the tile agreeing
  with the cell on the most of its four sides, then on the most of its
  corners that matter. A corner counts only where the cell's terrain goes on
  along both sides beside it (`TileNeighbors::reduced`): a cell inside the
  ground with the corner beyond empty takes an inner corner tile, and at an
  outer corner the corner cell doesn't matter. Among tiles that fit as well,
  the cell's own tile stays (a variant put by hand) and otherwise the lowest
  numbered wins; a terrain without a tile for every case (a 3 × 3 block of
  edges and corners, say, without lone tiles) still picks the closest.

Painting tiles with `set` and the fills leaves terrains alone: the cells
around keep their tiles.

### Scene files

Scene files store the area with tiles only, a string per row with a token
per cell (`.` for an empty cell, otherwise the tile number), so maps stay
readable and diffable; `collision` lists the tiles that aren't solid,
`animations` the animated ones, and `terrains` the terrains: each tile that
fits with the names of the neighbors it connects to, and the tiles
`joining` it; each is left out when empty:

```json
"tilemap": {
  "tileset": "assets/images/tiles.png",
  "tile_size": [16, 16],
  "collision": {"4": "one_way", "7": "passable"},
  "animations": {"9": {"frames": [9, 10, 11], "fps": 4.0}},
  "terrains": [
    {"name": "ground", "tiles": {"0": ["right", "down_right", "down"], "1": ["left", "right"]}, "joining": [16]}
  ],
  "origin": [0, 3],
  "rows": [". . 4 4", "1 1 1 1"]
}
```

A file with an unknown neighbor, two terrains of one name, or a tile in two
terrains or both fitting and joining one, fails to load.

Entities without a tilemap have no `tilemap` key. See
[render.md](render.md#tilemaps) and [physics.md](physics.md#tilemaps) for how
tilemaps are drawn and collide.

## Invariants

- A scene's `id` equals its key in `SceneManager::scenes`, and an entity's
  `id` equals its key in `Scene::entities`. `SceneManager::repair_ids` restores
  this for files written by older versions (the project loader calls it).
- Attribute names are non-empty and unique per entity.
- An attribute's value matches its `data_type`, and Float/Vector2 numbers are
  finite (JSON can't store infinity or NaN). `create_attribute` and
  `modify_attribute` enforce this; scene files that contain `null` numbers
  (written by older versions) load them as 0 with a warning.
- Deleting the active scene or the default camera (or an entity it's under),
  or a shared entity that a scene still references, is refused.
- An entity's parent is another entity of its scene, with no loop of
  parents, at most `MAX_HIERARCHY_DEPTH` deep, and each subtree is together
  in the scene's order, parents first. `set_parent` and `attach` keep this;
  `repair_hierarchy` restores it (the project loader calls it).

These invariants hold for code that goes through the methods; the fields are
public, so code writing them directly is responsible for keeping them.

## API overview

- **`SceneManager`**: scene CRUD (`create_scene`, `delete_scene`,
  `list_scene`, `get_scene[_mut]`, `get_scene_by_name`), shared-entity CRUD,
  active scene (`set_active_scene`, `get_active_scene[_mut]`,
  `clear_active_scene`), `repair_ids`.
- **`Scene`**: `is_active(entity)` and `is_visible(entity)`, what the
  engine's systems ask (see above), parents and children (see
  [above](#parents-and-children)), entity CRUD (`create_entity`,
  `delete_entity`, `list_entity`,
  `get_entity[_mut]`), `create_camera`, `create_physical_entity`, shared-entity
  references, batch attribute writes (`update_entity_attribute[s]`; a failing
  update doesn't block the others).
- **`Entity`**: resources (`add/remove/has/list/get` for images and sounds;
  `add_script`, which refuses a script the entity runs already,
  `remove_script(path)`, `set_script` to make one script its only one,
  `has_script`), tags (`add_tag`, `remove_tag`, `has_tag`; `validate_tag`
  checks one), attributes
  (`create_attribute`, `delete_attribute`, `modify_attribute`,
  `get_attribute[_mut]`, `get_attribute_by_name`, `list_attribute`), position
  (`get/set_x/y/z`, `get/set_position`), camera
  (`get/set_camera_width/height/zoom/rotation`, `set_camera_size`, `is_camera`).

```rust
let mut scene_manager = SceneManager::new();
let level_id = scene_manager.create_scene("Level_1")?;
let scene = scene_manager.get_scene_mut(level_id).ok_or("scene not found")?;

let player_id = scene.create_physical_entity(
    "Player",
    (100.0, 100.0, 0.0),
    PhysicsProperties { is_movable: true, affected_by_gravity: true, ..Default::default() },
)?;

let player = scene.get_entity_mut(player_id)?;
player.add_image(project_dir.join("assets/images/player.png"))?;
player.set_script(project_dir.join("assets/scripts/player.lua"))?;
```

## Known limitations

- Attribute lookups by name are linear scans.
- `get_x` / `get_y` / `get_z` return 0 when the attribute is missing or not a
  Float, indistinguishable from an actual 0.
- Shared entities exist in the data model but are not used by physics,
  rendering or scripting.
- Children inherit their parent's position, rotation, z and whether it's
  active and visible, but not its `scale`, `flip_x` / `flip_y`, `opacity` or
  `tint`.
- Under a turned parent, a child's place depends on both entities' sizes.
  An image's size is read once until the next game starts: an image file
  changed while editing places children of turned entities by its old
  size until then.
- Finding an entity's children goes through the scene's entities.

# Pathfinding (`src/pathfinding.rs`)

The shortest way from one cell of a grid to another through the cells that
can be walked, by A*: four ways, or eight without cutting corners. Scripts
find paths over a tilemap's cells or over cells the physics' colliders
block, with `find_path` (`scripting/path_bindings.rs`); games following a
path move along its points themselves (a tween, `set_velocity`).

## Key pieces

| Item | Responsibility |
|---|---|
| `find_path(start, goal, free, PathOptions)` | The cells from `start` to `goal`, both included, through cells `free(column, row)` says can be walked, or `None` |
| `PathOptions` | `diagonal` (true: eight ways), `max_cells` (4096: the most cells the search looks at) |
| `path_corners(path)` | A path's ends and the cells where it turns: what's left without the middles of straight runs |

## The search

Each step to a side costs 10, each diagonal 14 (√2 of it, near enough);
the estimate of what's left is the distance with these costs (diagonal
first, then straight), which never overestimates, so the path found is a
shortest one. Of cells with the same estimate, the one farthest along is
looked at first, which finds straight paths sooner. A diagonal step needs
the two cells beside it free, so a path never cuts a wall's corner. `free`
is asked about each cell once, when the search first reaches it, so it
can be costly (a physics query). The goal must be free; the start needn't
be (whoever looks for a path may stand against a wall). A search that has
looked at `max_cells` cells without reaching the goal gives up: an
unreachable goal on a grid without edges costs that many cells.

Of several shortest paths, which one is found depends on the order cells
are looked at: callers shouldn't count on one.

## In scripts

`find_path(scene_id, from_x, from_y, to_x, to_y [, options])` looks for a
way between two places of the world and returns its points, a list of
`{x = .., y = ..}` (the middles of the cells it goes through, the first
the start's cell's), or nil. The grid is either:

- a **tilemap**'s cells (option `tilemap`, its entity): those without a
  tile, or with a passable one, can be walked, within its grid (the cells
  its tiles span); solid, one-way and slope tiles block. The places are
  taken to the cells they're in (`Tilemap::cell_at`);
- or cells of `cell` world units (32), lined up from the world's origin:
  one can be walked when no collider overlaps it (a little inside its
  edges), but sensors' and those of the entities in `ignore` (an id or a
  list: the one looking for a path, usually). Tilemaps' tiles are
  colliders too. The physics' colliders are where its last step left them,
  as for every query.

Options: `tilemap`, `cell`, `diagonal`, `max_cells` (at most 1,000,000),
`ignore`, `corners` (true: only the path's ends and where it turns, for
an agent going straight from one to the next). Unknown options, values of
the wrong type, a `cell` below 1 and an entity that isn't a tilemap are
errors.

## Cost

Measured in a release build: a path 60 cells long in the open takes about
0.05 ms; a long one through a maze, the search looking at about 4,000
cells, about 1.4 ms. On a grid of colliders each cell the search reaches
is a physics query, so searches cost more there: keep `max_cells` near
what the level needs, and look for a path again only when the goal has
moved, not every frame.

## Known limitations

- Cells are of one size and either free or not: no costs of terrain
  (mud), no agents of their own size (a big agent can squeeze where a cell
  is free), no navigation meshes or any-angle paths (corners can make the
  points fewer, not the path shorter).
- Every search starts from scratch: nothing is cached between calls, and
  moving obstacles are seen only where the physics has them as the search
  runs. There is no steering or avoidance between agents.
- On a tilemap, a path keeps to the cells its tiles span; on colliders, a
  grid has no edges but `max_cells`.

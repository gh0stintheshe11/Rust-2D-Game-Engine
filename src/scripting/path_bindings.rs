//! `find_path`: A* paths for scripts, over a tilemap's cells or over cells
//! the physics' colliders block (see `crate::pathfinding`).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use mlua::{Table, Value};
use uuid::Uuid;

use super::audio_bindings::{bool_option, number_option, option_error, options};
use super::{LuaScripting, parse_uuid};
use crate::pathfinding::{PathOptions, find_path, path_corners};
use crate::physics::{PhysicsEngine, QueryOptions};
use crate::scene::{SceneManager, TileCollision};

const NAME: &str = "find_path";
/// Cells' size without a tilemap or a `cell` option.
const DEFAULT_CELL: f32 = 32.0;
/// The most cells a search can be told to look at.
const MAX_SEARCH: usize = 1_000_000;

/// `find_path`'s options.
struct Options {
    /// The tilemap whose cells are the grid; else cells colliders block
    tilemap: Option<Uuid>,
    cell: f32,
    path: PathOptions,
    /// Entities whose colliders don't block (the one looking for a path)
    ignore: HashSet<Uuid>,
    /// Only the path's ends and the cells where it turns
    corners: bool,
}

fn id_of(value: Value) -> mlua::Result<Uuid> {
    match value {
        Value::String(id) => parse_uuid(&id.to_str()?, "entity"),
        other => Err(option_error(
            NAME,
            format!("expected an entity id, got {}", other.type_name()),
        )),
    }
}

/// Read `find_path`'s options. Read before anything is borrowed: reading a
/// table can run Lua code.
fn read_options(table: Option<Table>) -> mlua::Result<Options> {
    let mut found = Options {
        tilemap: None,
        cell: DEFAULT_CELL,
        path: PathOptions::default(),
        ignore: HashSet::new(),
        corners: false,
    };
    for (key, value) in options(NAME, table)? {
        match key.as_str() {
            "tilemap" => found.tilemap = Some(id_of(value)?),
            "cell" => {
                let cell = number_option(NAME, &key, value)?;
                if !(cell.is_finite() && cell >= 1.0) {
                    return Err(option_error(
                        NAME,
                        format!("cell must be at least 1, got {}", cell),
                    ));
                }
                found.cell = cell;
            }
            "diagonal" => found.path.diagonal = bool_option(NAME, &key, value)?,
            "max_cells" => {
                let cells = number_option(NAME, &key, value)?;
                if !(cells.is_finite() && cells >= 1.0) {
                    return Err(option_error(
                        NAME,
                        format!("max_cells must be at least 1, got {}", cells),
                    ));
                }
                found.path.max_cells = (cells as usize).min(MAX_SEARCH);
            }
            "ignore" => match value {
                Value::Table(list) => {
                    for id in list.sequence_values::<Value>() {
                        found.ignore.insert(id_of(id?)?);
                    }
                }
                other => {
                    found.ignore.insert(id_of(other)?);
                }
            },
            "corners" => found.corners = bool_option(NAME, &key, value)?,
            unknown => {
                return Err(option_error(
                    NAME,
                    format!(
                        "unknown option '{}' (expected tilemap, cell, diagonal, max_cells, \
                         ignore, corners)",
                        unknown
                    ),
                ));
            }
        }
    }
    Ok(found)
}

impl LuaScripting {
    pub(crate) fn register_path_bindings(
        &mut self,
        physics_engine: &Rc<RefCell<PhysicsEngine>>,
        scene_manager: &Rc<RefCell<SceneManager>>,
    ) -> Result<(), mlua::Error> {
        // find_path(scene_id, from_x, from_y, to_x, to_y [, options]) -> the
        // points of the shortest way between two places, a list of {x, y}
        // (the middles of the cells it goes through, the first the start's),
        // or nil when there's none. The grid is a tilemap's cells (option
        // tilemap: empty and passable tiles can be walked, within its
        // grid), or else cells of `cell` units (32) any collider but a
        // sensor or one of `ignore` blocks. Options: tilemap, cell,
        // diagonal (true: eight ways, never cutting corners), max_cells
        // (4096: the most cells the search looks at), ignore (an entity id
        // or a list), corners (true: only the ends and where it turns).
        let physics = Rc::clone(physics_engine);
        let manager = Rc::clone(scene_manager);
        let find_path_binding = self.lua.create_function(
            move |lua,
                  (scene_id, from_x, from_y, to_x, to_y, options): (
                String,
                f32,
                f32,
                f32,
                f32,
                Option<Table>,
            )| {
                let options = read_options(options)?;
                let scene_id = parse_uuid(&scene_id, "scene")?;
                if ![from_x, from_y, to_x, to_y].iter().all(|v| v.is_finite()) {
                    return Err(option_error(NAME, "the places must be numbers".to_string()));
                }
                let (from, to) = ((from_x, from_y), (to_x, to_y));
                let path: Option<Vec<(f32, f32)>> = match options.tilemap {
                    Some(id) => {
                        let manager = manager.borrow();
                        let scene = manager.get_scene(scene_id).ok_or_else(|| {
                            option_error(NAME, format!("scene '{}' not found", scene_id))
                        })?;
                        let entity = scene.get_entity(id).map_err(|e| option_error(NAME, e))?;
                        let Some(tilemap) = &entity.tilemap else {
                            return Err(option_error(
                                NAME,
                                format!("'{}' isn't a tilemap", entity.name),
                            ));
                        };
                        let world = scene.world_transform_of(entity);
                        let origin = (world.x, world.y);
                        let (width, height) =
                            (tilemap.tile_size.0 as f32, tilemap.tile_size.1 as f32);
                        // Within its grid: empty cells and passable tiles
                        let bounds = tilemap.bounds();
                        let free = |column: i32, row: i32| {
                            let inside = bounds.is_some_and(|((x, y), (columns, rows))| {
                                column >= x
                                    && row >= y
                                    && i64::from(column) < i64::from(x) + i64::from(columns)
                                    && i64::from(row) < i64::from(y) + i64::from(rows)
                            });
                            inside
                                && tilemap.get(column, row).is_none_or(|tile| {
                                    tilemap.tile_collision(tile) == TileCollision::Passable
                                })
                        };
                        let start = tilemap.cell_at(origin, from);
                        let goal = tilemap.cell_at(origin, to);
                        find_path(start, goal, free, options.path).map(|cells| {
                            let cells = if options.corners {
                                path_corners(&cells)
                            } else {
                                cells
                            };
                            cells
                                .into_iter()
                                .map(|(column, row)| {
                                    (
                                        origin.0 + (column as f32 + 0.5) * width,
                                        origin.1 + (row as f32 + 0.5) * height,
                                    )
                                })
                                .collect()
                        })
                    }
                    None => {
                        let physics = physics.borrow();
                        let cell = options.cell;
                        // A cell's colliders, but for the edges it shares
                        let margin = (cell * 0.05).min(1.0);
                        let free = |column: i32, row: i32| {
                            let min = (column as f32 * cell + margin, row as f32 * cell + margin);
                            let size = (cell - 2.0 * margin, cell - 2.0 * margin);
                            physics
                                .query_rect(
                                    min,
                                    size,
                                    QueryOptions {
                                        sensors: false,
                                        exclude: None,
                                    },
                                )
                                .iter()
                                .all(|id| options.ignore.contains(id))
                        };
                        let cell_of = |(x, y): (f32, f32)| {
                            ((x / cell).floor() as i32, (y / cell).floor() as i32)
                        };
                        find_path(cell_of(from), cell_of(to), free, options.path).map(|cells| {
                            let cells = if options.corners {
                                path_corners(&cells)
                            } else {
                                cells
                            };
                            cells
                                .into_iter()
                                .map(|(column, row)| {
                                    ((column as f32 + 0.5) * cell, (row as f32 + 0.5) * cell)
                                })
                                .collect()
                        })
                    }
                };
                let Some(points) = path else {
                    return Ok(Value::Nil);
                };
                let list = lua.create_table_with_capacity(points.len(), 0)?;
                for (x, y) in points {
                    let point = lua.create_table_with_capacity(0, 2)?;
                    point.set("x", x)?;
                    point.set("y", y)?;
                    list.raw_push(point)?;
                }
                Ok(Value::Table(list))
            },
        )?;
        self.lua.globals().set("find_path", find_path_binding)?;
        Ok(())
    }
}

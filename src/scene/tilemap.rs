//! Tilemaps: a grid of tiles drawn from one tileset image, attached to an
//! entity.

use super::terrain::{MAX_TERRAINS, Terrain, TerrainTile, TileNeighbors, check_terrain_name};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Most columns, or rows, a tilemap can span.
pub const MAX_TILEMAP_SIDE: u32 = 1024;

/// Cells' columns and rows go from -`MAX_TILEMAP_COORDINATE` to
/// `MAX_TILEMAP_COORDINATE` (about a million): farther out, world positions
/// lose precision, and physics' voxel coordinates would overflow.
pub const MAX_TILEMAP_COORDINATE: i32 = 1 << 20;

/// Whether a column or row is one a cell can have.
fn in_range(coordinate: i64) -> bool {
    coordinate.abs() <= i64::from(MAX_TILEMAP_COORDINATE)
}

/// Most frames a tile animation has.
pub const MAX_TILE_ANIMATION_FRAMES: usize = 4096;

/// A tile of the tileset shown as other tiles in turn (water, torches,
/// grass in the wind). Cells keep the tile, which decides how they collide
/// and what scripts read; only the picture changes.
#[derive(Clone, Debug, PartialEq)]
pub struct TileAnimation {
    frames: Vec<u32>,
    fps: f32,
}

impl TileAnimation {
    /// Show `frames` (tile numbers) in turn, `fps` per second, looping.
    pub fn new(frames: Vec<u32>, fps: f32) -> Result<Self, String> {
        if frames.is_empty() || frames.len() > MAX_TILE_ANIMATION_FRAMES {
            return Err(format!(
                "a tile animation has 1 to {} frames, not {}",
                MAX_TILE_ANIMATION_FRAMES,
                frames.len()
            ));
        }
        if !(fps.is_finite() && fps > 0.0) {
            return Err(format!(
                "a tile animation's fps must be above 0, not {}",
                fps
            ));
        }
        Ok(Self { frames, fps })
    }

    pub fn frames(&self) -> &[u32] {
        &self.frames
    }

    pub fn fps(&self) -> f32 {
        self.fps
    }

    /// The tile shown `seconds` into the animation.
    pub fn frame_at(&self, seconds: f32) -> u32 {
        // (The float-to-int conversion saturates, and NaN becomes 0)
        let index = (seconds.max(0.0) * self.fps) as usize % self.frames.len();
        self.frames[index]
    }
}

/// How the cells with a tile collide, in a tilemap with `has_collision`.
/// Set per tile of the tileset, like the tile's picture.
///
/// A slope is solid below a line across its cell (see
/// [`shape`](Self::shape)): a 45° one rises a cell over a cell, a gentle one
/// a cell over two, as a lower half and an upper half next to each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileCollision {
    /// Solid from every side: ground, walls, ceilings
    #[default]
    Solid,
    /// Solid only from above (a one-way platform): bodies jump up through
    /// it and land on it
    OneWay,
    /// Not solid: decoration
    Passable,
    /// A 45° slope rising to the right: from the bottom-left corner to the
    /// top-right one
    SlopeUpRight,
    /// A 45° slope rising to the left: from the bottom-right corner to the
    /// top-left one
    SlopeUpLeft,
    /// The lower half of a gentle slope rising to the right: from the
    /// bottom-left corner to the middle of the right side
    GentleUpRightLow,
    /// The upper half of a gentle slope rising to the right: from the
    /// middle of the left side to the top-right corner
    GentleUpRightHigh,
    /// The upper half of a gentle slope rising to the left: from the
    /// top-left corner to the middle of the right side
    GentleUpLeftHigh,
    /// The lower half of a gentle slope rising to the left: from the middle
    /// of the left side to the bottom-right corner
    GentleUpLeftLow,
}

impl TileCollision {
    /// Every kind, as the editor lists them.
    pub const ALL: [TileCollision; 9] = [
        TileCollision::Solid,
        TileCollision::OneWay,
        TileCollision::Passable,
        TileCollision::SlopeUpRight,
        TileCollision::SlopeUpLeft,
        TileCollision::GentleUpRightLow,
        TileCollision::GentleUpRightHigh,
        TileCollision::GentleUpLeftHigh,
        TileCollision::GentleUpLeftLow,
    ];

    /// Whether it's one of the slopes.
    pub fn is_slope(self) -> bool {
        !matches!(
            self,
            TileCollision::Solid | TileCollision::OneWay | TileCollision::Passable
        )
    }

    /// The solid part of a cell: the corners of a convex polygon, in the
    /// cell's own units (from (0, 0), its top-left corner, to (1, 1)), in
    /// clockwise order on screen (+y down) from its top: the whole cell for
    /// a solid or one-way tile, the part below its line for a slope, and
    /// nothing for a passable one.
    pub fn shape(self) -> &'static [(f32, f32)] {
        match self {
            TileCollision::Solid | TileCollision::OneWay => {
                &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            }
            TileCollision::Passable => &[],
            TileCollision::SlopeUpRight => &[(1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
            TileCollision::SlopeUpLeft => &[(0.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
            TileCollision::GentleUpRightLow => &[(1.0, 0.5), (1.0, 1.0), (0.0, 1.0)],
            TileCollision::GentleUpRightHigh => &[(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.5)],
            TileCollision::GentleUpLeftHigh => &[(0.0, 0.0), (1.0, 0.5), (1.0, 1.0), (0.0, 1.0)],
            TileCollision::GentleUpLeftLow => &[(0.0, 0.5), (1.0, 1.0), (0.0, 1.0)],
        }
    }

    /// A slope's surface, the line it's solid below: its left and right
    /// ends, in the cell's own units (see [`shape`](Self::shape)). `None`
    /// for the other kinds.
    pub fn surface(self) -> Option<[(f32, f32); 2]> {
        let (left, right) = match self {
            TileCollision::SlopeUpRight => (1.0, 0.0),
            TileCollision::SlopeUpLeft => (0.0, 1.0),
            TileCollision::GentleUpRightLow => (1.0, 0.5),
            TileCollision::GentleUpRightHigh => (0.5, 0.0),
            TileCollision::GentleUpLeftHigh => (0.0, 0.5),
            TileCollision::GentleUpLeftLow => (0.5, 1.0),
            TileCollision::Solid | TileCollision::OneWay | TileCollision::Passable => {
                return None;
            }
        };
        Some([(0.0, left), (1.0, right)])
    }
}

/// A grid of tiles drawn from one tileset image. Cell (0, 0) has its
/// top-left corner at the entity's `x`/`y`; columns grow to the right and
/// rows downwards, and cells can have negative coordinates (within
/// ±[`MAX_TILEMAP_COORDINATE`]).
///
/// The grid grows to include every cell that gets a tile (up to
/// [`MAX_TILEMAP_SIDE`] columns and rows); scene files store only the area
/// that has tiles.
#[derive(Clone, Debug, PartialEq)]
pub struct Tilemap {
    /// The tileset: an image cut into a grid of `tile_size` cells, numbered
    /// from 0 left to right, then top to bottom (like a sprite sheet).
    pub tileset: PathBuf,
    /// A tile's width and height, in tileset pixels and in world units.
    pub tile_size: (u32, u32),
    /// Cell coordinates of the grid's first column and row
    origin: (i32, i32),
    /// Columns and rows
    size: (u32, u32),
    /// Row-major cells: 0 is empty, n is tile n - 1
    cells: Vec<u32>,
    /// How tiles of the tileset collide, for those that aren't solid
    collision: BTreeMap<u32, TileCollision>,
    /// Tiles of the tileset that are animated
    animations: BTreeMap<u32, TileAnimation>,
    /// Sets of tiles that fit together, for auto-tiling; a tile is in one
    /// at most
    terrains: Vec<Terrain>,
}

impl Tilemap {
    /// An empty tilemap.
    pub fn new(tileset: PathBuf, tile_size: (u32, u32)) -> Self {
        Self {
            tileset,
            tile_size: (tile_size.0.max(1), tile_size.1.max(1)),
            origin: (0, 0),
            size: (0, 0),
            cells: Vec::new(),
            collision: BTreeMap::new(),
            animations: BTreeMap::new(),
            terrains: Vec::new(),
        }
    }

    /// The tilemap's terrains, in order: sets of its tileset's tiles that
    /// fit together, which [`paint_terrain`](Self::paint_terrain) picks
    /// among.
    pub fn terrains(&self) -> &[Terrain] {
        &self.terrains
    }

    /// The index of the terrain with this name.
    pub fn terrain_index(&self, name: &str) -> Option<usize> {
        self.terrains
            .iter()
            .position(|terrain| terrain.name() == name)
    }

    /// Add a terrain without tiles, last; returns its index. Its name can't
    /// be blank or another terrain's, and a tilemap has at most
    /// [`MAX_TERRAINS`].
    pub fn add_terrain(&mut self, name: &str) -> Result<usize, String> {
        if self.terrains.len() >= MAX_TERRAINS {
            return Err(format!("a tilemap has at most {} terrains", MAX_TERRAINS));
        }
        check_terrain_name(name, self.terrains.iter().map(Terrain::name))?;
        self.terrains.push(Terrain::new(name.to_string()));
        Ok(self.terrains.len() - 1)
    }

    /// Rename a terrain, as for [`add_terrain`](Self::add_terrain).
    pub fn rename_terrain(&mut self, terrain: usize, name: &str) -> Result<(), String> {
        let current = self
            .terrains
            .get(terrain)
            .ok_or_else(|| no_terrain(terrain))?;
        if current.name() == name {
            return Ok(());
        }
        check_terrain_name(name, self.terrains.iter().map(Terrain::name))?;
        self.terrains[terrain].set_name(name.to_string());
        Ok(())
    }

    /// Remove a terrain (those after it move up); cells holding its tiles
    /// keep them. Returns whether there was one.
    pub fn remove_terrain(&mut self, terrain: usize) -> bool {
        if terrain >= self.terrains.len() {
            return false;
        }
        self.terrains.remove(terrain);
        true
    }

    /// Make a tile of the tileset one of a terrain's (fitting some
    /// neighbors, or joining it), and no other terrain's; or with `None`,
    /// take it out of the terrain.
    pub fn set_terrain_tile(
        &mut self,
        terrain: usize,
        tile: u32,
        kind: Option<TerrainTile>,
    ) -> Result<(), String> {
        if terrain >= self.terrains.len() {
            return Err(no_terrain(terrain));
        }
        stored(Some(tile))?;
        if kind.is_some() {
            for other in &mut self.terrains {
                other.set_tile(tile, None);
            }
        }
        self.terrains[terrain].set_tile(tile, kind);
        Ok(())
    }

    /// The terrain a tile of the tileset is one of, by index, and how.
    pub fn tile_terrain(&self, tile: u32) -> Option<(usize, TerrainTile)> {
        self.terrains
            .iter()
            .enumerate()
            .find_map(|(index, terrain)| terrain.tile(tile).map(|kind| (index, kind)))
    }

    /// Paint cells with a terrain (by index), or with `None` empty them,
    /// then fit the terrain tiles of these cells and those around them to
    /// their neighbors: each gets the tile of its terrain that best fits
    /// the neighbors holding that terrain too ([`Terrain::best_tile`]), and
    /// keeps its own when it fits as well as any. Cells holding a tile that
    /// joins a terrain ([`TerrainTile::Joins`]) count as that terrain and
    /// keep their tile, painted with it or not. Returns the cells that
    /// changed, the neighbors fitted again included. The grid grows as for
    /// [`set`](Self::set); cells it can't take change nothing, and neither
    /// does a terrain without tiles to put in cells.
    pub fn paint_terrain(
        &mut self,
        cells: &[(i32, i32)],
        terrain: Option<usize>,
    ) -> Result<Vec<(i32, i32)>, String> {
        let painted = self.terrain_to_paint(terrain)?;
        // Emptying changes only cells of the grid
        let within: Vec<(i32, i32)>;
        let cells = if painted.is_none() {
            within = cells
                .iter()
                .copied()
                .filter(|&(column, row)| self.index(column, row).is_some())
                .collect();
            &within[..]
        } else {
            cells
        };
        let Some(&(column, row)) = cells.first() else {
            return Ok(Vec::new());
        };
        let (mut first, mut last) = ((column, row), (column, row));
        for &(column, row) in cells {
            first = (first.0.min(column), first.1.min(row));
            last = (last.0.max(column), last.1.max(row));
        }
        if painted.is_some() {
            // The grid grows once, for every cell
            self.include_area(first, last)?;
        }

        // The area that can change: the cells and those around them, within
        // the grid (which isn't empty now), as it was
        let grid_first = (i64::from(self.origin.0), i64::from(self.origin.1));
        let grid_last = (
            grid_first.0 + i64::from(self.size.0) - 1,
            grid_first.1 + i64::from(self.size.1) - 1,
        );
        let area_first = (
            (i64::from(first.0) - 1).max(grid_first.0),
            (i64::from(first.1) - 1).max(grid_first.1),
        );
        let area_last = (
            (i64::from(last.0) + 1).min(grid_last.0),
            (i64::from(last.1) + 1).min(grid_last.1),
        );
        let width = (area_last.0 - area_first.0 + 1) as usize;
        let height = (area_last.1 - area_first.1 + 1) as usize;
        let grid_width = self.size.0 as usize;
        // Where the area's cell (x, y) is in the grid
        let grid_index = |x: usize, y: usize| {
            (area_first.1 - grid_first.1) as usize * grid_width
                + y * grid_width
                + (area_first.0 - grid_first.0) as usize
                + x
        };
        let before: Vec<u32> = (0..height)
            .flat_map(|y| {
                let start = grid_index(0, y);
                self.cells[start..start + width].iter().copied()
            })
            .collect();
        // The cells painted and those around them
        let mut touched = vec![false; width * height];
        for &(column, row) in cells {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let x = i64::from(column) + dx - area_first.0;
                    let y = i64::from(row) + dy - area_first.1;
                    if (0..width as i64).contains(&x) && (0..height as i64).contains(&y) {
                        touched[y as usize * width + x as usize] = true;
                    }
                }
            }
        }

        let terrain_of = self.terrain_lookup();
        let terrain_at = |map: &Self, column: i32, row: i32| {
            map.get(column, row)
                .and_then(|tile| terrain_of.get(&tile).copied())
        };
        for &(column, row) in cells {
            let Some(index) = self.index(column, row) else {
                continue;
            };
            match painted {
                // A cell of the terrain already keeps its tile, if it fits
                Some((terrain, _)) if terrain_at(self, column, row) == Some(terrain) => {}
                // Any of the terrain's tiles, fitted below
                Some((_, tile)) => self.cells[index] = tile + 1,
                None => self.cells[index] = 0,
            }
        }
        // Fitting a cell changes its tile but not its terrain, so the cells
        // can be fitted in any order
        let cell_at = |x: usize, y: usize| {
            (
                (area_first.0 + x as i64) as i32,
                (area_first.1 + y as i64) as i32,
            )
        };
        for (place, _) in touched.iter().enumerate().filter(|(_, touched)| **touched) {
            let (column, row) = cell_at(place % width, place / width);
            let Some(tile) = self.get(column, row) else {
                continue;
            };
            let Some(&terrain) = terrain_of.get(&tile) else {
                continue;
            };
            if self.terrains[terrain].tile(tile) == Some(TerrainTile::Joins) {
                continue;
            }
            let mut neighbors = TileNeighbors::NONE;
            for (neighbor, _, (dx, dy)) in TileNeighbors::DIRECTIONS {
                let (next_column, next_row) = (column.saturating_add(dx), row.saturating_add(dy));
                if terrain_at(self, next_column, next_row) == Some(terrain) {
                    neighbors = neighbors.with(neighbor);
                }
            }
            if let Some(best) = self.terrains[terrain].best_tile(neighbors, Some(tile))
                && let Some(index) = self.index(column, row)
            {
                self.cells[index] = best + 1;
            }
        }
        Ok(touched
            .iter()
            .enumerate()
            .filter(|&(place, touched)| {
                *touched && self.cells[grid_index(place % width, place / width)] != before[place]
            })
            .map(|(place, _)| cell_at(place % width, place / width))
            .collect())
    }

    /// [`paint_terrain`](Self::paint_terrain) every cell from `columns.0`
    /// to `columns.1` and from `rows.0` to `rows.1` (inclusive, either way
    /// round). Emptying, only cells of the grid change; painting, a
    /// rectangle the grid can't take changes nothing.
    pub fn fill_rect_terrain(
        &mut self,
        columns: (i32, i32),
        rows: (i32, i32),
        terrain: Option<usize>,
    ) -> Result<Vec<(i32, i32)>, String> {
        self.terrain_to_paint(terrain)?;
        let mut first = (columns.0.min(columns.1), rows.0.min(rows.1));
        let mut last = (columns.0.max(columns.1), rows.0.max(rows.1));
        if terrain.is_some() {
            // Checked before listing the cells (the grid can't be larger)
            check_span(first, last)?;
        } else {
            let Some((origin, size)) = self.grid_bounds() else {
                return Ok(Vec::new());
            };
            let end = (
                (i64::from(origin.0) + i64::from(size.0) - 1) as i32,
                (i64::from(origin.1) + i64::from(size.1) - 1) as i32,
            );
            first = (first.0.max(origin.0), first.1.max(origin.1));
            last = (last.0.min(end.0), last.1.min(end.1));
        }
        let cells: Vec<(i32, i32)> = (first.1..=last.1)
            .flat_map(|row| (first.0..=last.0).map(move |column| (column, row)))
            .collect();
        self.paint_terrain(&cells, terrain)
    }

    /// A paint bucket for terrains: [`paint_terrain`](Self::paint_terrain)
    /// the cell and every cell connected to it through sides, within
    /// [`bounds`](Self::bounds), that holds what it holds: a tile of the
    /// same terrain, or for a cell holding no terrain's tile, the same tile
    /// (or nothing). None change when the cell is beyond the bounds.
    pub fn flood_fill_terrain(
        &mut self,
        column: i32,
        row: i32,
        terrain: Option<usize>,
    ) -> Result<Vec<(i32, i32)>, String> {
        self.terrain_to_paint(terrain)?;
        let terrain_of = self.terrain_lookup();
        // What a cell holds, as far as terrains go
        let kind = |stored: u32| match stored.checked_sub(1).and_then(|tile| terrain_of.get(&tile))
        {
            Some(terrain) => (Some(*terrain), 0),
            None => (None, stored),
        };
        let region = self.region(column, row, |start, cell| kind(start) == kind(cell));
        self.paint_terrain(&region, terrain)
    }

    /// The terrain painted, checked, and the tile its cells start with
    /// before they're fitted; `None` for emptying.
    fn terrain_to_paint(&self, terrain: Option<usize>) -> Result<Option<(usize, u32)>, String> {
        let Some(index) = terrain else {
            return Ok(None);
        };
        let terrain = self.terrains.get(index).ok_or_else(|| no_terrain(index))?;
        let tile = terrain.first_fitting_tile().ok_or_else(|| {
            format!(
                "terrain {:?} has no tiles to put in cells yet",
                terrain.name()
            )
        })?;
        Ok(Some((index, tile)))
    }

    /// Each terrain tile's terrain.
    fn terrain_lookup(&self) -> BTreeMap<u32, usize> {
        self.terrains
            .iter()
            .enumerate()
            .flat_map(|(index, terrain)| terrain.tiles().map(move |(tile, _)| (tile, index)))
            .collect()
    }

    /// How a tile of the tileset is animated, if it is.
    pub fn tile_animation(&self, tile: u32) -> Option<&TileAnimation> {
        self.animations.get(&tile)
    }

    /// Animate a tile of the tileset, or with `None` stop animating it.
    pub fn set_tile_animation(&mut self, tile: u32, animation: Option<TileAnimation>) {
        match animation {
            Some(animation) => self.animations.insert(tile, animation),
            None => self.animations.remove(&tile),
        };
    }

    /// The animated tiles of the tileset, in tile order.
    pub fn tile_animations(&self) -> impl Iterator<Item = (u32, &TileAnimation)> {
        self.animations
            .iter()
            .map(|(tile, animation)| (*tile, animation))
    }

    /// Whether any tile of the tileset is animated.
    pub fn has_animations(&self) -> bool {
        !self.animations.is_empty()
    }

    /// The tile a cell with `tile` shows `seconds` into its animation:
    /// `tile` itself unless it's animated.
    pub fn shown_tile(&self, tile: u32, seconds: f32) -> u32 {
        self.animations
            .get(&tile)
            .map_or(tile, |animation| animation.frame_at(seconds))
    }

    /// How the cells with this tile of the tileset collide.
    pub fn tile_collision(&self, tile: u32) -> TileCollision {
        self.collision.get(&tile).copied().unwrap_or_default()
    }

    /// Set how the cells with this tile of the tileset collide.
    pub fn set_tile_collision(&mut self, tile: u32, collision: TileCollision) {
        if collision == TileCollision::Solid {
            self.collision.remove(&tile);
        } else {
            self.collision.insert(tile, collision);
        }
    }

    /// The tile at a cell, if it has one.
    pub fn get(&self, column: i32, row: i32) -> Option<u32> {
        let index = self.index(column, row)?;
        self.cells[index].checked_sub(1)
    }

    /// Put `tile` in a cell, or with `None` empty it; returns whether the
    /// cell changed. The grid grows as needed; a tilemap can't span more
    /// than [`MAX_TILEMAP_SIDE`] columns or rows, and cells' columns and
    /// rows are within ±[`MAX_TILEMAP_COORDINATE`].
    pub fn set(&mut self, column: i32, row: i32, tile: Option<u32>) -> Result<bool, String> {
        let stored = stored(tile)?;
        let index = match self.index(column, row) {
            Some(index) => index,
            // Emptying a cell outside the grid changes nothing
            None if stored == 0 => return Ok(false),
            None => {
                self.include(column, row)?;
                self.index(column, row)
                    .expect("the grid now includes the cell")
            }
        };
        let changed = self.cells[index] != stored;
        self.cells[index] = stored;
        Ok(changed)
    }

    /// Put `tile` in every cell from `columns.0` to `columns.1` and from
    /// `rows.0` to `rows.1` (inclusive, either way round), or with `None`
    /// empty them; returns the cells that changed. The grid grows as for
    /// [`set`](Self::set), and a rectangle it can't take changes nothing.
    pub fn fill_rect(
        &mut self,
        columns: (i32, i32),
        rows: (i32, i32),
        tile: Option<u32>,
    ) -> Result<Vec<(i32, i32)>, String> {
        let stored = stored(tile)?;
        let mut first = (columns.0.min(columns.1), rows.0.min(rows.1));
        let mut last = (columns.0.max(columns.1), rows.0.max(rows.1));
        if stored != 0 {
            self.include_area(first, last)?;
        } else {
            // Emptying: only cells of the grid can change
            let Some((origin, size)) = self.grid_bounds() else {
                return Ok(Vec::new());
            };
            let end = (
                (i64::from(origin.0) + i64::from(size.0) - 1) as i32,
                (i64::from(origin.1) + i64::from(size.1) - 1) as i32,
            );
            first = (first.0.max(origin.0), first.1.max(origin.1));
            last = (last.0.min(end.0), last.1.min(end.1));
        }
        let mut changed = Vec::new();
        for row in first.1..=last.1 {
            for column in first.0..=last.0 {
                if let Some(index) = self.index(column, row)
                    && self.cells[index] != stored
                {
                    self.cells[index] = stored;
                    changed.push((column, row));
                }
            }
        }
        Ok(changed)
    }

    /// Put in every cell from `columns.0` to `columns.1` and from `rows.0`
    /// to `rows.1` (inclusive, either way round) the tile `tile_at(column,
    /// row)` gives it, or with `None` empty it: a pattern, like a
    /// multi-tile brush repeated. Returns the cells that changed. The grid
    /// grows to take the whole rectangle, as for [`set`](Self::set), and a
    /// rectangle it can't take changes nothing.
    pub fn fill_rect_with(
        &mut self,
        columns: (i32, i32),
        rows: (i32, i32),
        mut tile_at: impl FnMut(i32, i32) -> Option<u32>,
    ) -> Result<Vec<(i32, i32)>, String> {
        let first = (columns.0.min(columns.1), rows.0.min(rows.1));
        let last = (columns.0.max(columns.1), rows.0.max(rows.1));
        // Checked before `tile_at` runs for every cell (the grid can't be
        // larger)
        check_span(first, last)?;
        let mut tiles = Vec::new();
        for row in first.1..=last.1 {
            for column in first.0..=last.0 {
                tiles.push(stored(tile_at(column, row))?);
            }
        }
        self.include_area(first, last)?;
        let mut tiles = tiles.into_iter();
        let mut changed = Vec::new();
        for row in first.1..=last.1 {
            for column in first.0..=last.0 {
                let Some(stored) = tiles.next() else {
                    break;
                };
                if let Some(index) = self.index(column, row)
                    && self.cells[index] != stored
                {
                    self.cells[index] = stored;
                    changed.push((column, row));
                }
            }
        }
        Ok(changed)
    }

    /// Put `tile` (or with `None`, nothing) in the cell and every cell
    /// connected to it through sides, not corners, that holds what it holds,
    /// within [`bounds`](Self::bounds): a paint bucket. Returns the cells
    /// that changed; none when the cell is beyond the bounds or holds that
    /// already.
    pub fn flood_fill(
        &mut self,
        column: i32,
        row: i32,
        tile: Option<u32>,
    ) -> Result<Vec<(i32, i32)>, String> {
        let stored = stored(tile)?;
        if self.stored_at(column, row) == stored {
            return Ok(Vec::new());
        }
        let region = self.region(column, row, |start, cell| start == cell);
        for &(column, row) in &region {
            if let Some(index) = self.index(column, row) {
                self.cells[index] = stored;
            }
        }
        Ok(region)
    }

    /// Like [`flood_fill`](Self::flood_fill), each cell of the region
    /// getting the tile `tile_at(column, row)` gives it (a pattern). Returns
    /// the cells that changed.
    pub fn flood_fill_with(
        &mut self,
        column: i32,
        row: i32,
        mut tile_at: impl FnMut(i32, i32) -> Option<u32>,
    ) -> Result<Vec<(i32, i32)>, String> {
        let region = self.region(column, row, |start, cell| start == cell);
        let tiles = region
            .iter()
            .map(|&(column, row)| stored(tile_at(column, row)))
            .collect::<Result<Vec<u32>, String>>()?;
        let mut changed = Vec::new();
        for ((column, row), stored) in region.into_iter().zip(tiles) {
            if let Some(index) = self.index(column, row)
                && self.cells[index] != stored
            {
                self.cells[index] = stored;
                changed.push((column, row));
            }
        }
        Ok(changed)
    }

    /// The cell and every cell connected to it through sides, within
    /// [`bounds`](Self::bounds), holding what `same(start, cell)` says is
    /// like what the cell holds (as stored: 0 for nothing, a tile + 1): the
    /// region a paint bucket fills. Empty when the cell is beyond the
    /// bounds.
    fn region(&self, column: i32, row: i32, same: impl Fn(u32, u32) -> bool) -> Vec<(i32, i32)> {
        let Some((origin, size)) = self.bounds() else {
            return Vec::new();
        };
        let (width, height) = (i64::from(size.0), i64::from(size.1));
        // A cell's place in the bounds, if it's in them
        let place = |column: i32, row: i32| {
            let x = i64::from(column) - i64::from(origin.0);
            let y = i64::from(row) - i64::from(origin.1);
            (x >= 0 && y >= 0 && x < width && y < height).then(|| (y * width + x) as usize)
        };
        let Some(start) = place(column, row) else {
            return Vec::new();
        };
        let target = self.stored_at(column, row);
        let mut seen = vec![false; (width * height) as usize];
        seen[start] = true;
        let mut pending = vec![(column, row)];
        let mut region = Vec::new();
        while let Some((column, row)) = pending.pop() {
            if !same(target, self.stored_at(column, row)) {
                continue;
            }
            region.push((column, row));
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (next_column, next_row) = (column.wrapping_add(dx), row.wrapping_add(dy));
                if let Some(next) = place(next_column, next_row)
                    && !seen[next]
                {
                    seen[next] = true;
                    pending.push((next_column, next_row));
                }
            }
        }
        region
    }

    /// What a cell holds as stored: 0 for nothing, a tile + 1.
    fn stored_at(&self, column: i32, row: i32) -> u32 {
        self.index(column, row).map_or(0, |index| self.cells[index])
    }

    /// Every cell with a tile: `((column, row), tile)`, row by row.
    pub fn tiles(&self) -> impl Iterator<Item = ((i32, i32), u32)> + '_ {
        let (columns, _) = self.size;
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| **cell != 0)
            .map(move |(index, cell)| {
                let index = index as i64;
                let column = self.origin.0 as i64 + index % columns as i64;
                let row = self.origin.1 as i64 + index / columns as i64;
                ((column as i32, row as i32), cell - 1)
            })
    }

    /// The tiles of the cells in `columns` × `rows` (both inclusive ranges
    /// of cell coordinates), row by row. Cheaper than [`tiles`](Self::tiles)
    /// when only a part of the map is visible.
    pub fn tiles_in(
        &self,
        columns: (i32, i32),
        rows: (i32, i32),
    ) -> impl Iterator<Item = ((i32, i32), u32)> + '_ {
        // The part of a range within the grid (in i64, like the offsets
        // below, so no sum overflows)
        let within = |range: (i32, i32), origin: i32, size: u32| {
            let first = i64::from(range.0).max(i64::from(origin));
            let last = i64::from(range.1).min(i64::from(origin) + i64::from(size) - 1);
            (first, last)
        };
        let (first_column, last_column) = within(columns, self.origin.0, self.size.0);
        let (first_row, last_row) = within(rows, self.origin.1, self.size.1);
        // Each row's cells in range as one slice: no index math or bounds
        // check per cell (this runs for every visible cell, every frame)
        let width = self.size.0 as usize;
        let start = (first_column - i64::from(self.origin.0)).max(0) as usize;
        let count = (last_column - first_column + 1).max(0) as usize;
        // No column in range (the range is beside the grid): no row either,
        // since `start` may then be past the row's end
        let last_row = if count == 0 { first_row - 1 } else { last_row };
        (first_row..=last_row).flat_map(move |row| {
            let row_start = (row - i64::from(self.origin.1)) as usize * width + start;
            self.cells[row_start..row_start + count]
                .iter()
                .enumerate()
                .filter(|(_, cell)| **cell != 0)
                .map(move |(offset, cell)| {
                    let column = first_column + offset as i64;
                    ((column as i32, row as i32), cell - 1)
                })
        })
    }

    /// At least as many as the cells with a tile: the grid's size, which
    /// unlike [`tile_count`](Self::tile_count) costs nothing to compute.
    pub fn tile_count_bound(&self) -> i64 {
        self.size.0 as i64 * self.size.1 as i64
    }

    /// How many cells have a tile.
    pub fn tile_count(&self) -> usize {
        self.cells.iter().filter(|cell| **cell != 0).count()
    }

    /// The cells with tiles span this area: `(first column, first row)` and
    /// `(columns, rows)`; `None` without tiles.
    pub fn bounds(&self) -> Option<((i32, i32), (u32, u32))> {
        let mut tiles = self.tiles();
        let ((column, row), _) = tiles.next()?;
        let (mut min, mut max) = ((column, row), (column, row));
        for ((column, row), _) in tiles {
            min = (min.0.min(column), min.1.min(row));
            max = (max.0.max(column), max.1.max(row));
        }
        let size = ((max.0 - min.0 + 1) as u32, (max.1 - min.1 + 1) as u32);
        Some((min, size))
    }

    /// The grid the map has grown to: `(first column, first row)` and
    /// `(columns, rows)`, at least as large as [`bounds`](Self::bounds) (it
    /// doesn't shrink when tiles are erased). Unlike `bounds`, it costs
    /// nothing to compute.
    pub fn grid_bounds(&self) -> Option<((i32, i32), (u32, u32))> {
        (!self.cells.is_empty()).then_some((self.origin, self.size))
    }

    /// Remove every tile.
    pub fn clear(&mut self) {
        self.origin = (0, 0);
        self.size = (0, 0);
        self.cells.clear();
    }

    /// The cell containing a world position, for a map whose cell (0, 0)
    /// has its top-left corner at `map_position` (the entity's `x`/`y`).
    pub fn cell_at(&self, map_position: (f32, f32), world: (f32, f32)) -> (i32, i32) {
        let (width, height) = (self.tile_size.0 as f32, self.tile_size.1 as f32);
        let column = ((world.0 - map_position.0) / width).floor();
        let row = ((world.1 - map_position.1) / height).floor();
        (saturate(column), saturate(row))
    }

    fn index(&self, column: i32, row: i32) -> Option<usize> {
        let x = column as i64 - self.origin.0 as i64;
        let y = row as i64 - self.origin.1 as i64;
        let (columns, rows) = (self.size.0 as i64, self.size.1 as i64);
        (x >= 0 && y >= 0 && x < columns && y < rows).then(|| (y * columns + x) as usize)
    }

    /// Grow the grid to include a cell, keeping the tiles where they are.
    fn include(&mut self, column: i32, row: i32) -> Result<(), String> {
        self.include_area((column, row), (column, row))
    }

    /// Grow the grid to include the cells from `first` to `last` (columns
    /// and rows, `first` the smaller), keeping the tiles where they are, or
    /// change nothing when it can't.
    fn include_area(&mut self, first: (i32, i32), last: (i32, i32)) -> Result<(), String> {
        for (column, row) in [first, last] {
            if !(in_range(column.into()) && in_range(row.into())) {
                return Err(format!(
                    "cell {}, {} is out of range: columns and rows go from -{} to {}",
                    column, row, MAX_TILEMAP_COORDINATE, MAX_TILEMAP_COORDINATE
                ));
            }
        }
        let (first, last) = (
            (i64::from(first.0), i64::from(first.1)),
            (i64::from(last.0), i64::from(last.1)),
        );
        let (min, max) = if self.cells.is_empty() {
            (first, last)
        } else {
            let (origin_x, origin_y) = (self.origin.0 as i64, self.origin.1 as i64);
            (
                (origin_x.min(first.0), origin_y.min(first.1)),
                (
                    (origin_x + self.size.0 as i64 - 1).max(last.0),
                    (origin_y + self.size.1 as i64 - 1).max(last.1),
                ),
            )
        };
        let (columns, rows) = (max.0 - min.0 + 1, max.1 - min.1 + 1);
        if columns > MAX_TILEMAP_SIDE as i64 || rows > MAX_TILEMAP_SIDE as i64 {
            let cell = if (first.0, first.1) == (min.0, min.1) {
                last
            } else {
                first
            };
            return Err(format!(
                "a tilemap can't span more than {} columns or rows (cell {}, {})",
                MAX_TILEMAP_SIDE, cell.0, cell.1
            ));
        }
        if (min, (columns, rows))
            == (
                (self.origin.0 as i64, self.origin.1 as i64),
                (self.size.0 as i64, self.size.1 as i64),
            )
        {
            return Ok(());
        }
        let mut cells = vec![0; (columns * rows) as usize];
        for ((x, y), tile) in self.tiles() {
            let index = (y as i64 - min.1) * columns + (x as i64 - min.0);
            cells[index as usize] = tile + 1;
        }
        self.origin = (min.0 as i32, min.1 as i32);
        self.size = (columns as u32, rows as u32);
        self.cells = cells;
        Ok(())
    }
}

/// The error for a terrain index a tilemap doesn't have.
fn no_terrain(terrain: usize) -> String {
    format!("the tilemap has no terrain {}", terrain)
}

/// Why the grid can't take the cells from `first` to `last` (columns and
/// rows, `first` the smaller), if it can't for its size alone.
fn check_span(first: (i32, i32), last: (i32, i32)) -> Result<(), String> {
    let columns = i64::from(last.0) - i64::from(first.0) + 1;
    let rows = i64::from(last.1) - i64::from(first.1) + 1;
    if columns > i64::from(MAX_TILEMAP_SIDE) || rows > i64::from(MAX_TILEMAP_SIDE) {
        return Err(format!(
            "a tilemap can't span more than {} columns or rows",
            MAX_TILEMAP_SIDE
        ));
    }
    Ok(())
}

/// How a cell stores `tile`: 0 for none, the tile + 1 otherwise.
fn stored(tile: Option<u32>) -> Result<u32, String> {
    match tile {
        Some(tile) => tile
            .checked_add(1)
            .ok_or_else(|| format!("tile {} is too large", tile)),
        None => Ok(0),
    }
}

fn saturate(value: f32) -> i32 {
    // Float-to-int conversion saturates (and NaN becomes 0)
    value as i32
}

/// How a tilemap is stored in scene files: the area with tiles, one string
/// per row with a token per cell, `.` for an empty cell and otherwise the
/// tile number.
#[derive(Serialize, Deserialize)]
struct StoredTilemap {
    tileset: PathBuf,
    tile_size: (u32, u32),
    /// Tiles that aren't solid
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    collision: BTreeMap<u32, TileCollision>,
    /// Animated tiles
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    animations: BTreeMap<u32, StoredAnimation>,
    /// Sets of tiles that fit together
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    terrains: Vec<Terrain>,
    origin: (i32, i32),
    rows: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct StoredAnimation {
    frames: Vec<u32>,
    fps: f32,
}

impl Serialize for Tilemap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (origin, (columns, rows)) = self.bounds().unwrap_or(((0, 0), (0, 0)));
        let rows = (0..rows as i32)
            .map(|y| {
                (0..columns as i32)
                    .map(|x| match self.get(origin.0 + x, origin.1 + y) {
                        Some(tile) => tile.to_string(),
                        None => ".".to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        StoredTilemap {
            tileset: self.tileset.clone(),
            tile_size: self.tile_size,
            collision: self.collision.clone(),
            animations: self
                .animations
                .iter()
                .map(|(tile, animation)| {
                    let stored = StoredAnimation {
                        frames: animation.frames.clone(),
                        fps: animation.fps,
                    };
                    (*tile, stored)
                })
                .collect(),
            terrains: self.terrains.clone(),
            origin,
            rows,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Tilemap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;

        let stored = StoredTilemap::deserialize(deserializer)?;
        let rows: Vec<Vec<&str>> = stored
            .rows
            .iter()
            .map(|row| row.split_whitespace().collect())
            .collect();
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns > MAX_TILEMAP_SIDE as usize || rows.len() > MAX_TILEMAP_SIDE as usize {
            return Err(D::Error::custom(format!(
                "a tilemap can't span more than {} columns or rows",
                MAX_TILEMAP_SIDE
            )));
        }
        // The first and the last cell must be in range
        for (count, first) in [(columns, stored.origin.0), (rows.len(), stored.origin.1)] {
            let last = i64::from(first) + count as i64 - 1;
            if count > 0 && !(in_range(first.into()) && in_range(last)) {
                return Err(D::Error::custom(format!(
                    "tilemap cells out of range: columns and rows go from -{} to {}",
                    MAX_TILEMAP_COORDINATE, MAX_TILEMAP_COORDINATE
                )));
            }
        }

        // One allocation for the whole grid
        let mut cells = vec![0; columns * rows.len()];
        for (y, row) in rows.iter().enumerate() {
            for (x, token) in row.iter().enumerate() {
                if *token == "." {
                    continue;
                }
                let tile: u32 = token.parse().map_err(|_| {
                    D::Error::custom(format!("invalid tile {:?} in tilemap row {}", token, y))
                })?;
                cells[y * columns + x] = tile
                    .checked_add(1)
                    .ok_or_else(|| D::Error::custom(format!("tile {} is too large", tile)))?;
            }
        }
        let mut tilemap = Tilemap::new(stored.tileset, stored.tile_size);
        for (tile, collision) in stored.collision {
            tilemap.set_tile_collision(tile, collision);
        }
        for (tile, animation) in stored.animations {
            let animation = TileAnimation::new(animation.frames, animation.fps)
                .map_err(|e| D::Error::custom(format!("tile {}: {}", tile, e)))?;
            tilemap.set_tile_animation(tile, Some(animation));
        }
        if stored.terrains.len() > MAX_TERRAINS {
            return Err(D::Error::custom(format!(
                "a tilemap has at most {} terrains",
                MAX_TERRAINS
            )));
        }
        let mut terrain_tiles = BTreeSet::new();
        for (index, terrain) in stored.terrains.iter().enumerate() {
            let before = stored.terrains[..index].iter().map(Terrain::name);
            check_terrain_name(terrain.name(), before).map_err(D::Error::custom)?;
            for (tile, _) in terrain.tiles() {
                if tile.checked_add(1).is_none() {
                    return Err(D::Error::custom(format!("tile {} is too large", tile)));
                }
                if !terrain_tiles.insert(tile) {
                    return Err(D::Error::custom(format!(
                        "tile {} is in two terrains",
                        tile
                    )));
                }
            }
        }
        tilemap.terrains = stored.terrains;
        if !cells.is_empty() {
            tilemap.origin = stored.origin;
            tilemap.size = (columns as u32, rows.len() as u32);
            tilemap.cells = cells;
        }
        Ok(tilemap)
    }
}

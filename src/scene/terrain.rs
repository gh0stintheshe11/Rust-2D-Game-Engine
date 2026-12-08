//! Terrains: tiles of a tileset that fit together (ground with its edges and
//! corners, say), among which a tilemap picks the tile that fits each cell's
//! neighbors (auto-tiling).

use serde::de::{Error, SeqAccess, Visitor};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Most terrains a tilemap can have.
pub const MAX_TERRAINS: usize = 64;

/// Longest name of a terrain, in characters.
pub const MAX_TERRAIN_NAME_LENGTH: usize = 64;

/// Some of a cell's eight neighbors: those a terrain's tile connects to (its
/// ground goes on into them), or those holding the same terrain as a cell.
/// Rows grow downwards, so `UP` is the cell above.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TileNeighbors(u8);

impl TileNeighbors {
    pub const NONE: Self = Self(0);
    pub const UP: Self = Self(1);
    pub const UP_RIGHT: Self = Self(1 << 1);
    pub const RIGHT: Self = Self(1 << 2);
    pub const DOWN_RIGHT: Self = Self(1 << 3);
    pub const DOWN: Self = Self(1 << 4);
    pub const DOWN_LEFT: Self = Self(1 << 5);
    pub const LEFT: Self = Self(1 << 6);
    pub const UP_LEFT: Self = Self(1 << 7);
    /// The four sides
    pub const SIDES: Self = Self(1 | 1 << 2 | 1 << 4 | 1 << 6);
    /// The four corners
    pub const CORNERS: Self = Self(1 << 1 | 1 << 3 | 1 << 5 | 1 << 7);
    pub const ALL: Self = Self(0xff);

    /// Each neighbor, its name in scene files, and its column and row from
    /// the cell's, clockwise from the one above.
    pub const DIRECTIONS: [(Self, &'static str, (i32, i32)); 8] = [
        (Self::UP, "up", (0, -1)),
        (Self::UP_RIGHT, "up_right", (1, -1)),
        (Self::RIGHT, "right", (1, 0)),
        (Self::DOWN_RIGHT, "down_right", (1, 1)),
        (Self::DOWN, "down", (0, 1)),
        (Self::DOWN_LEFT, "down_left", (-1, 1)),
        (Self::LEFT, "left", (-1, 0)),
        (Self::UP_LEFT, "up_left", (-1, -1)),
    ];

    /// The neighbors as bits, `UP` the lowest, clockwise.
    pub fn bits(self) -> u8 {
        self.0
    }

    pub fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    /// Whether all of `other`'s neighbors are among these.
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// These and `other`'s.
    pub fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// These but `other`'s.
    pub fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    /// These, with `other`'s taken out if they're in, put in if not.
    pub fn toggled(self, other: Self) -> Self {
        Self(self.0 ^ other.0)
    }

    /// These without the corners whose two sides aren't both in: a corner
    /// counts only where the ground goes on along both sides beside it (a
    /// cell inside the ground with the corner beyond empty shows an inner
    /// corner; at an outer corner, the corner cell doesn't matter).
    pub fn reduced(self) -> Self {
        let mut bits = self.0;
        for (corner, side, other_side) in [
            (Self::UP_RIGHT, Self::UP, Self::RIGHT),
            (Self::DOWN_RIGHT, Self::DOWN, Self::RIGHT),
            (Self::DOWN_LEFT, Self::DOWN, Self::LEFT),
            (Self::UP_LEFT, Self::UP, Self::LEFT),
        ] {
            if !(self.contains(side) && self.contains(other_side)) {
                bits &= !corner.0;
            }
        }
        Self(bits)
    }

    /// How well a tile connecting to these fits a cell whose neighbors
    /// holding its terrain are `cell` (already [`reduced`](Self::reduced)):
    /// the sides on which they agree, then the corners, once corners that
    /// don't matter are left out.
    fn fit(self, cell: Self) -> (u32, u32) {
        let agree = !(self.reduced().0 ^ cell.0);
        (
            (agree & Self::SIDES.0).count_ones(),
            (agree & Self::CORNERS.0).count_ones(),
        )
    }
}

/// Stored as the list of the neighbors' names: `["right", "down"]`.
impl Serialize for TileNeighbors {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let names: Vec<&str> = Self::DIRECTIONS
            .iter()
            .filter(|(neighbor, ..)| self.contains(*neighbor))
            .map(|(_, name, _)| *name)
            .collect();
        let mut sequence = serializer.serialize_seq(Some(names.len()))?;
        for name in names {
            sequence.serialize_element(name)?;
        }
        sequence.end()
    }
}

impl<'de> Deserialize<'de> for TileNeighbors {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Names;

        impl<'de> Visitor<'de> for Names {
            type Value = TileNeighbors;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a list of neighbors, like [\"right\", \"down\"]")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut names: A) -> Result<Self::Value, A::Error> {
                let mut neighbors = TileNeighbors::NONE;
                while let Some(name) = names.next_element::<String>()? {
                    let (neighbor, ..) = TileNeighbors::DIRECTIONS
                        .iter()
                        .find(|(_, known, _)| *known == name)
                        .ok_or_else(|| {
                            A::Error::custom(format!(
                                "unknown neighbor {:?} (up, up_right, right, down_right, down, \
                                 down_left, left or up_left)",
                                name
                            ))
                        })?;
                    neighbors = neighbors.with(*neighbor);
                }
                Ok(neighbors)
            }
        }

        deserializer.deserialize_seq(Names)
    }
}

/// How a tile of the tileset is one of a terrain's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainTile {
    /// Put in cells whose neighbors holding the terrain best fit these:
    /// the neighbors it connects to
    Fits(TileNeighbors),
    /// Counts as the terrain for the cells around it, but painting never
    /// puts it in a cell or changes it: a tile placed by hand, like a slope
    /// on a hill of the terrain
    Joins,
}

/// A terrain of a tilemap: tiles of its tileset that fit together, each
/// with the neighbors it connects to, and tiles that join it. A cell
/// painted with the terrain gets its tile that best fits the neighbors
/// holding the terrain too (see
/// [`Tilemap::paint_terrain`](super::Tilemap::paint_terrain)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StoredTerrain", into = "StoredTerrain")]
pub struct Terrain {
    name: String,
    tiles: BTreeMap<u32, TerrainTile>,
}

impl Terrain {
    pub(super) fn new(name: String) -> Self {
        Self {
            name,
            tiles: BTreeMap::new(),
        }
    }

    /// Its name, unique among the tilemap's terrains.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn set_name(&mut self, name: String) {
        self.name = name;
    }

    /// Its tiles, in order, and how each is one of its.
    pub fn tiles(&self) -> impl Iterator<Item = (u32, TerrainTile)> + '_ {
        self.tiles.iter().map(|(tile, kind)| (*tile, *kind))
    }

    /// How a tile is one of the terrain's, or `None` when it isn't.
    pub fn tile(&self, tile: u32) -> Option<TerrainTile> {
        self.tiles.get(&tile).copied()
    }

    /// Whether the terrain has no tiles at all.
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// The lowest numbered tile painting can put in cells, if it has one
    /// (it can't be painted without).
    pub fn first_fitting_tile(&self) -> Option<u32> {
        self.tiles
            .iter()
            .find(|(_, kind)| matches!(kind, TerrainTile::Fits(_)))
            .map(|(tile, _)| *tile)
    }

    pub(super) fn set_tile(&mut self, tile: u32, kind: Option<TerrainTile>) {
        match kind {
            Some(kind) => self.tiles.insert(tile, kind),
            None => self.tiles.remove(&tile),
        };
    }

    /// The terrain's tile that best fits a cell whose neighbors holding the
    /// terrain are `neighbors`, among those it puts in cells: the one
    /// agreeing with them on the most sides, then on the most corners that
    /// matter. Among tiles that fit as well, `current` (the cell's tile)
    /// stays, and otherwise the lowest numbered wins. `None` when the
    /// terrain has no tiles to put in cells.
    pub fn best_tile(&self, neighbors: TileNeighbors, current: Option<u32>) -> Option<u32> {
        let cell = neighbors.reduced();
        // The first tile fitting best is the lowest numbered (the tiles are
        // in order)
        let mut best: Option<(u32, (u32, u32))> = None;
        let mut current_fit = None;
        for (&tile, kind) in &self.tiles {
            let TerrainTile::Fits(connects) = kind else {
                continue;
            };
            let fit = connects.fit(cell);
            if Some(tile) == current {
                current_fit = Some(fit);
            }
            if best.is_none_or(|(_, best_fit)| fit > best_fit) {
                best = Some((tile, fit));
            }
        }
        let (tile, fit) = best?;
        if current_fit == Some(fit) {
            return current;
        }
        Some(tile)
    }
}

/// How a terrain is stored in scene files: the tiles put in cells with
/// their neighbors' names, and those that join it.
#[derive(Serialize, Deserialize)]
struct StoredTerrain {
    name: String,
    #[serde(default)]
    tiles: BTreeMap<u32, TileNeighbors>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    joining: BTreeSet<u32>,
}

impl TryFrom<StoredTerrain> for Terrain {
    type Error = String;

    fn try_from(stored: StoredTerrain) -> Result<Self, String> {
        let mut tiles: BTreeMap<u32, TerrainTile> = stored
            .tiles
            .into_iter()
            .map(|(tile, neighbors)| (tile, TerrainTile::Fits(neighbors)))
            .collect();
        for tile in stored.joining {
            if tiles.insert(tile, TerrainTile::Joins).is_some() {
                return Err(format!(
                    "tile {} both fits and joins terrain {:?}",
                    tile, stored.name
                ));
            }
        }
        Ok(Self {
            name: stored.name,
            tiles,
        })
    }
}

impl From<Terrain> for StoredTerrain {
    fn from(terrain: Terrain) -> Self {
        let mut stored = StoredTerrain {
            name: terrain.name,
            tiles: BTreeMap::new(),
            joining: BTreeSet::new(),
        };
        for (tile, kind) in terrain.tiles {
            match kind {
                TerrainTile::Fits(neighbors) => {
                    stored.tiles.insert(tile, neighbors);
                }
                TerrainTile::Joins => {
                    stored.joining.insert(tile);
                }
            }
        }
        stored
    }
}

/// Why a terrain name can't be used, if it can't: it must have something
/// besides spaces, at most [`MAX_TERRAIN_NAME_LENGTH`] characters, and
/// differ from `others`.
pub(super) fn check_terrain_name<'a>(
    name: &str,
    mut others: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("a terrain needs a name".to_string());
    }
    if name.chars().count() > MAX_TERRAIN_NAME_LENGTH {
        return Err(format!(
            "a terrain's name has at most {} characters",
            MAX_TERRAIN_NAME_LENGTH
        ));
    }
    if others.any(|other| other == name) {
        return Err(format!("there is a terrain named {:?} already", name));
    }
    Ok(())
}

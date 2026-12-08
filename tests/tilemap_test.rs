//! Tilemaps: the grid of tiles, and how scene files store it.

use rust_2d_game_engine::scene::{
    Entity, MAX_TERRAINS, MAX_TILEMAP_COORDINATE, MAX_TILEMAP_SIDE, TerrainTile, TileAnimation,
    TileCollision, TileNeighbors, Tilemap,
};
use std::path::PathBuf;

fn tilemap() -> Tilemap {
    Tilemap::new(PathBuf::from("/game/assets/images/tiles.png"), (16, 16))
}

#[test]
fn test_cells_grow_in_every_direction() {
    let mut map = tilemap();
    assert_eq!(map.get(0, 0), None);
    assert_eq!(map.bounds(), None);
    assert_eq!(map.set(0, 0, None), Ok(false), "emptying an empty cell");

    assert_eq!(map.set(2, 1, Some(5)), Ok(true));
    assert_eq!(map.set(-3, -2, Some(0)), Ok(true));
    assert_eq!(map.set(2, 1, Some(5)), Ok(false), "unchanged");
    assert_eq!(map.get(2, 1), Some(5));
    assert_eq!(map.get(-3, -2), Some(0));
    assert_eq!(map.get(0, 0), None, "between the tiles");
    assert_eq!(map.tile_count(), 2);
    assert_eq!(map.bounds(), Some(((-3, -2), (6, 4))));
    assert_eq!(
        map.tiles().collect::<Vec<_>>(),
        vec![((-3, -2), 0), ((2, 1), 5)],
        "row by row"
    );
    assert_eq!(
        map.tiles_in((0, 10), (-10, 10)).collect::<Vec<_>>(),
        vec![((2, 1), 5)],
        "only the asked columns"
    );
    // Ranges beside the grid (it spans columns -3 to 2, rows -2 to 1)
    for (columns, rows) in [
        ((3, 50), (-10, 10)),
        ((-50, -4), (-10, 10)),
        ((-10, 10), (2, 50)),
        ((-10, 10), (-50, -3)),
        ((40, 60), (40, 60)),
        ((5, 1), (-10, 10)),
    ] {
        assert_eq!(
            map.tiles_in(columns, rows).count(),
            0,
            "{:?} x {:?}",
            columns,
            rows
        );
    }

    assert_eq!(map.set(-3, -2, None), Ok(true));
    assert_eq!(map.bounds(), Some(((2, 1), (1, 1))));
    map.clear();
    assert_eq!(map.tile_count(), 0);
}

#[test]
fn test_maps_have_a_size_limit() {
    let mut map = tilemap();
    map.set(0, 0, Some(1)).unwrap();
    let far = MAX_TILEMAP_SIDE as i32;
    assert!(map.set(far, 0, Some(1)).is_err(), "too wide");
    assert!(map.set(0, -far, Some(1)).is_err(), "too tall");
    assert!(map.set(far - 1, 0, Some(1)).is_ok(), "exactly the limit");
    assert!(
        map.set(0, 0, Some(u32::MAX)).is_err(),
        "tile number overflow"
    );
}

#[test]
fn test_cells_stay_within_the_coordinate_range() {
    // Farther out, physics' voxel coordinates overflowed (a panic in debug
    // builds) when a script set a tile at i32::MAX
    let max = MAX_TILEMAP_COORDINATE;
    let mut map = tilemap();
    for (column, row) in [
        (max + 1, 0),
        (0, -max - 1),
        (i32::MAX, i32::MAX),
        (i32::MIN, 0),
    ] {
        assert!(
            map.set(column, row, Some(1)).is_err(),
            "{}, {}",
            column,
            row
        );
    }
    assert_eq!(map.tile_count(), 0);
    assert_eq!(map.set(max, -max, Some(1)), Ok(true));
    assert_eq!(map.set(max + 1, -max, None), Ok(false), "emptying is fine");

    // Scene files too: the first and the last cell must be in range
    let stored = |origin: (i32, i32)| {
        serde_json::from_value::<Tilemap>(serde_json::json!({
            "tileset": "tiles.png",
            "tile_size": [16, 16],
            "origin": [origin.0, origin.1],
            "rows": ["1 2", "3 4"]
        }))
    };
    assert!(stored((max - 1, -max)).is_ok());
    assert!(stored((max, 0)).is_err(), "the last column is out of range");
    assert!(stored((0, max)).is_err(), "the last row is out of range");
    assert!(stored((-max - 1, 0)).is_err());
    assert!(stored((i32::MAX, i32::MIN)).is_err());
}

/// The map's rows as text: `.` for an empty cell, the tile number
/// otherwise, over the bounds of its tiles.
fn rows(map: &Tilemap) -> Vec<String> {
    let Some((origin, size)) = map.bounds() else {
        return Vec::new();
    };
    (0..size.1 as i32)
        .map(|y| {
            (0..size.0 as i32)
                .map(|x| match map.get(origin.0 + x, origin.1 + y) {
                    Some(tile) => tile.to_string(),
                    None => ".".to_string(),
                })
                .collect()
        })
        .collect()
}

#[test]
fn test_rectangles_are_filled_and_emptied() {
    let mut map = tilemap();
    let changed = map.fill_rect((3, 0), (2, 0), Some(4)).unwrap();
    assert_eq!(changed.len(), 12, "corners either way round, inclusive");
    assert_eq!(rows(&map), ["4444", "4444", "4444"]);
    assert_eq!(map.bounds(), Some(((0, 0), (4, 3))));
    // Only what changes is reported
    let changed = map.fill_rect((1, 2), (3, 3), Some(4)).unwrap();
    assert_eq!(changed, vec![(1, 3), (2, 3)]);
    let changed = map.fill_rect((2, 1), (1, 2), None).unwrap();
    assert_eq!(changed.len(), 4);
    assert_eq!(rows(&map), ["4444", "4..4", "4..4", ".44."]);
    // Emptying far beyond the grid only empties what's there
    let changed = map
        .fill_rect(
            (-MAX_TILEMAP_COORDINATE, MAX_TILEMAP_COORDINATE),
            (2, 2),
            None,
        )
        .unwrap();
    assert_eq!(changed, vec![(0, 2), (3, 2)]);
    assert!(
        tilemap()
            .fill_rect((0, 5), (0, 5), None)
            .unwrap()
            .is_empty()
    );

    // Too large: nothing changes
    let before = map.clone();
    let side = MAX_TILEMAP_SIDE as i32;
    assert!(map.fill_rect((0, side), (0, 0), Some(1)).is_err());
    assert!(
        map.fill_rect((0, 0), (0, MAX_TILEMAP_COORDINATE + 1), Some(1))
            .is_err()
    );
    assert!(map.fill_rect((0, 0), (0, 0), Some(u32::MAX)).is_err());
    assert_eq!(map, before);
    // As large as can be: fine
    let mut map = tilemap();
    let changed = map.fill_rect((0, side - 1), (0, 0), Some(0)).unwrap();
    assert_eq!(changed.len(), MAX_TILEMAP_SIDE as usize);
}

#[test]
fn test_flood_fills_spread_through_sides_within_the_bounds() {
    let mut map = tilemap();
    // A room of 1s with a gap in its wall, and a corner-only neighbour
    for (row, text) in ["11111", "1...1", "1.1.1", "1...1", "11.11"]
        .iter()
        .enumerate()
    {
        for (column, cell) in text.chars().enumerate() {
            if cell == '1' {
                map.set(column as i32, row as i32, Some(1)).unwrap();
            }
        }
    }
    // The inside: spreads through the gap at the bottom, but not past the
    // bounds of the tiles
    let changed = map.flood_fill(1, 1, Some(7)).unwrap();
    assert_eq!(changed.len(), 9);
    assert_eq!(rows(&map), ["11111", "17771", "17171", "17771", "11711"]);
    // The walls: every 1 that touches another through a side
    let changed = map.flood_fill(0, 0, Some(2)).unwrap();
    assert_eq!(changed.len(), 15);
    assert_eq!(rows(&map), ["22222", "27772", "27172", "27772", "22722"]);
    // Erasing a region; the lone 1 inside stays
    map.flood_fill(2, 1, None).unwrap();
    assert_eq!(rows(&map), ["22222", "2...2", "2.1.2", "2...2", "22.22"]);

    // Nothing to do: the same tile, outside the bounds, an empty map
    assert!(map.flood_fill(0, 0, Some(2)).unwrap().is_empty());
    assert!(map.flood_fill(9, 9, Some(3)).unwrap().is_empty());
    assert!(map.flood_fill(-1, 0, Some(3)).unwrap().is_empty());
    assert!(tilemap().flood_fill(0, 0, Some(3)).unwrap().is_empty());
    assert!(map.flood_fill(0, 0, Some(u32::MAX)).is_err());
}

#[test]
fn test_world_positions_to_cells() {
    let map = tilemap();
    let origin = (100.0, 50.0);
    assert_eq!(map.cell_at(origin, (100.0, 50.0)), (0, 0));
    assert_eq!(map.cell_at(origin, (131.9, 65.9)), (1, 0));
    assert_eq!(
        map.cell_at(origin, (99.0, 49.0)),
        (-1, -1),
        "left of and above"
    );
    assert_eq!(map.cell_at(origin, (f32::NAN, 1e30)), (0, i32::MAX));
}

#[test]
fn test_scene_files_store_the_area_with_tiles() {
    let mut map = tilemap();
    map.set(10, 5, Some(3)).unwrap();
    map.set(12, 6, Some(0)).unwrap();
    // Erased edges don't count
    map.set(40, 40, Some(1)).unwrap();
    map.set(40, 40, None).unwrap();

    let json = serde_json::to_value(&map).unwrap();
    assert_eq!(json["origin"], serde_json::json!([10, 5]));
    assert_eq!(json["rows"], serde_json::json!(["3 . .", ". . 0"]));
    let read: Tilemap = serde_json::from_value(json).unwrap();
    assert_eq!(read.get(10, 5), Some(3));
    assert_eq!(read.get(12, 6), Some(0));
    assert_eq!(read.tile_count(), 2);
    assert_eq!(read.bounds(), map.bounds());

    for bad in [
        serde_json::json!({"tileset": "t.png", "tile_size": [16, 16], "origin": [0, 0], "rows": ["1 x"]}),
        serde_json::json!({"tileset": "t.png", "tile_size": [16, 16], "origin": [i32::MAX, 0], "rows": ["1 1"]}),
        serde_json::json!({"tileset": "t.png", "tile_size": [16, 16], "origin": [0, 0], "rows": ["4294967295"]}),
    ] {
        assert!(
            serde_json::from_value::<Tilemap>(bad.clone()).is_err(),
            "{}",
            bad
        );
    }
}

#[test]
fn test_entities_without_a_tilemap_store_none() {
    let entity = Entity::new(uuid::Uuid::new_v4(), "plain").unwrap();
    let json = serde_json::to_value(&entity).unwrap();
    assert!(
        json.get("tilemap").is_none(),
        "old scene files stay as they were"
    );
    let read: Entity = serde_json::from_value(json).unwrap();
    assert!(read.tilemap.is_none());
}

#[test]
fn test_tiles_collide_as_set_per_tile() {
    let mut map = tilemap();
    map.set(0, 0, Some(3)).unwrap();
    assert_eq!(map.tile_collision(3), TileCollision::Solid, "by default");
    map.set_tile_collision(3, TileCollision::OneWay);
    map.set_tile_collision(5, TileCollision::Passable);
    assert_eq!(map.tile_collision(3), TileCollision::OneWay);

    // Scene files list the tiles that aren't solid
    let json = serde_json::to_value(&map).unwrap();
    assert_eq!(
        json["collision"],
        serde_json::json!({"3": "one_way", "5": "passable"})
    );
    let read: Tilemap = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(read, map);

    // Solid again: not listed, and a map without the key is all solid
    map.set_tile_collision(3, TileCollision::Solid);
    map.set_tile_collision(5, TileCollision::Solid);
    let json = serde_json::to_value(&map).unwrap();
    assert!(json.get("collision").is_none(), "{}", json);
    assert_eq!(serde_json::from_value::<Tilemap>(json).unwrap(), map);

    let mut bad = serde_json::to_value(&map).unwrap();
    bad["collision"] = serde_json::json!({"1": "bouncy"});
    assert!(serde_json::from_value::<Tilemap>(bad).is_err());
}

#[test]
fn test_slopes_have_their_shapes_and_names() {
    let mut map = tilemap();
    map.set_tile_collision(1, TileCollision::SlopeUpRight);
    map.set_tile_collision(2, TileCollision::GentleUpLeftLow);
    let json = serde_json::to_value(&map).unwrap();
    assert_eq!(
        json["collision"],
        serde_json::json!({"1": "slope_up_right", "2": "gentle_up_left_low"})
    );
    assert_eq!(serde_json::from_value::<Tilemap>(json).unwrap(), map);

    for kind in TileCollision::ALL {
        let shape = kind.shape();
        assert_eq!(kind.surface().is_some(), kind.is_slope(), "{:?}", kind);
        if kind == TileCollision::Passable {
            assert!(shape.is_empty());
            continue;
        }
        // A convex polygon in its cell, clockwise on screen (+y down): what
        // the physics engine expects
        let corners = shape.len();
        assert!(corners >= 3, "{:?}", kind);
        let mut area = 0.0;
        for i in 0..corners {
            let (a, b, c) = (shape[i], shape[(i + 1) % corners], shape[(i + 2) % corners]);
            assert!((0.0..=1.0).contains(&a.0) && (0.0..=1.0).contains(&a.1));
            let turn = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
            assert!(turn > 0.0, "{:?}: convex, clockwise on screen", kind);
            area += a.0 * b.1 - b.0 * a.1;
        }
        let expected = match kind {
            TileCollision::Solid | TileCollision::OneWay => 1.0,
            TileCollision::GentleUpRightLow | TileCollision::GentleUpLeftLow => 0.25,
            TileCollision::GentleUpRightHigh | TileCollision::GentleUpLeftHigh => 0.75,
            _ => 0.5,
        };
        assert_eq!(area / 2.0, expected, "{:?}", kind);
        // A slope's surface is the polygon's top edge, left to right
        if let Some([left, right]) = kind.surface() {
            assert!(left.0 == 0.0 && right.0 == 1.0);
            assert!(
                shape.contains(&left) && shape.contains(&right),
                "{:?}",
                kind
            );
        }
    }
    // The two halves of a gentle slope meet halfway up
    let high = |kind: TileCollision| kind.surface().unwrap();
    assert_eq!(high(TileCollision::GentleUpRightLow)[1], (1.0, 0.5));
    assert_eq!(high(TileCollision::GentleUpRightHigh)[0], (0.0, 0.5));
    assert_eq!(high(TileCollision::GentleUpLeftHigh)[1], (1.0, 0.5));
    assert_eq!(high(TileCollision::GentleUpLeftLow)[0], (0.0, 0.5));
}

#[test]
fn test_tiles_can_be_animated() {
    assert!(TileAnimation::new(Vec::new(), 4.0).is_err(), "no frames");
    assert!(TileAnimation::new(vec![1, 2], 0.0).is_err(), "no speed");
    assert!(TileAnimation::new(vec![1, 2], f32::NAN).is_err());
    let animation = TileAnimation::new(vec![4, 5, 6], 2.0).unwrap();
    // Half a second per frame, looping
    let shown: Vec<u32> = [0.0, 0.4, 0.5, 1.2, 1.5, 3.0]
        .iter()
        .map(|seconds| animation.frame_at(*seconds))
        .collect();
    assert_eq!(shown, vec![4, 4, 5, 6, 4, 4]);
    assert_eq!(animation.frame_at(-1.0), 4);

    let mut map = tilemap();
    map.set(0, 0, Some(4)).unwrap();
    assert!(!map.has_animations());
    map.set_tile_animation(4, Some(animation));
    assert_eq!((map.shown_tile(4, 0.6), map.shown_tile(7, 0.6)), (5, 7));
    assert_eq!(map.get(0, 0), Some(4), "the cell keeps its tile");

    // Scene files list the animated tiles
    let json = serde_json::to_value(&map).unwrap();
    assert_eq!(
        json["animations"],
        serde_json::json!({"4": {"frames": [4, 5, 6], "fps": 2.0}})
    );
    assert_eq!(
        serde_json::from_value::<Tilemap>(json.clone()).unwrap(),
        map
    );
    let mut bad = json;
    bad["animations"]["4"]["frames"] = serde_json::json!([]);
    assert!(serde_json::from_value::<Tilemap>(bad).is_err());

    map.set_tile_animation(4, None);
    let json = serde_json::to_value(&map).unwrap();
    assert!(json.get("animations").is_none(), "{}", json);
}

/// Neighbors by name: `"right down"`.
fn neighbors(names: &str) -> TileNeighbors {
    names
        .split_whitespace()
        .fold(TileNeighbors::NONE, |found, name| {
            let (neighbor, ..) = TileNeighbors::DIRECTIONS
                .iter()
                .find(|(_, known, _)| *known == name)
                .unwrap_or_else(|| panic!("no neighbor {}", name));
            found.with(*neighbor)
        })
}

/// A "ground" terrain like a tileset's 3 x 3 block of edges and corners
/// around the middle, with an inner corner (the ground beyond its top-left
/// corner missing) and a tile on its own: tiles 0 to 10.
fn ground(map: &mut Tilemap) -> usize {
    let terrain = map.add_terrain("ground").unwrap();
    let tiles = [
        "right down_right down",                                    // 0 top-left
        "left right down_left down down_right",                     // 1 top
        "left down_left down",                                      // 2 top-right
        "up up_right right down_right down",                        // 3 left
        "up up_right right down_right down down_left left up_left", // 4 middle
        "up up_left left down_left down",                           // 5 right
        "up up_right right",                                        // 6 bottom-left
        "left up_left up up_right right",                           // 7 bottom
        "left up_left up",                                          // 8 bottom-right
        "up up_right right down_right down down_left left",         // 9 inner corner
        "",                                                         // 10 alone
    ];
    for (tile, names) in tiles.iter().enumerate() {
        map.set_terrain_tile(
            terrain,
            tile as u32,
            Some(TerrainTile::Fits(neighbors(names))),
        )
        .unwrap();
    }
    terrain
}

/// The tiles of `columns` x `rows` cells from (0, 0), a row per string.
fn picture(map: &Tilemap, columns: i32, rows: i32) -> Vec<String> {
    (0..rows)
        .map(|row| {
            (0..columns)
                .map(|column| {
                    map.get(column, row)
                        .map_or(".".to_string(), |t| t.to_string())
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

#[test]
fn test_neighbors_leave_out_corners_that_dont_matter() {
    // A corner counts where the ground goes on along both sides beside it
    assert_eq!(
        neighbors("up up_right right down_left").reduced(),
        neighbors("up up_right right")
    );
    assert_eq!(TileNeighbors::ALL.reduced(), TileNeighbors::ALL);
    assert_eq!(
        neighbors("up_left down_right").reduced(),
        TileNeighbors::NONE
    );
    let some = neighbors("up left");
    assert!(some.contains(TileNeighbors::UP) && !some.contains(TileNeighbors::RIGHT));
    assert_eq!(some.toggled(TileNeighbors::UP), TileNeighbors::LEFT);
    assert_eq!(some.without(TileNeighbors::LEFT), TileNeighbors::UP);
    assert_eq!(TileNeighbors::from_bits(some.bits()), some);
}

#[test]
fn test_terrains_pick_the_tile_that_fits_the_neighbors() {
    let mut map = tilemap();
    let terrain = ground(&mut map);
    assert_eq!(map.terrain_index("ground"), Some(terrain));
    assert_eq!(
        map.tile_terrain(4),
        Some((terrain, TerrainTile::Fits(TileNeighbors::ALL)))
    );
    assert_eq!(map.tile_terrain(11), None);

    // A block: its corners, edges and middle
    let changed = map
        .fill_rect_terrain((0, 3), (0, 2), Some(terrain))
        .unwrap();
    assert_eq!(changed.len(), 12);
    assert_eq!(picture(&map, 4, 3), vec!["0 1 1 2", "3 4 4 5", "6 7 7 8"]);

    // A cell on its own, and one ground cell taken out of the block: the
    // cells around it fit it again, the one past its corner as an inner
    // corner
    map.paint_terrain(&[(6, 0)], Some(terrain)).unwrap();
    assert_eq!(map.get(6, 0), Some(10));
    let changed = map.paint_terrain(&[(0, 0)], None).unwrap();
    assert_eq!(picture(&map, 4, 3), vec![". 0 1 2", "0 9 4 5", "6 7 7 8"]);
    assert_eq!(
        changed,
        vec![(0, 0), (1, 0), (0, 1), (1, 1)],
        "the cells that changed, row by row"
    );

    // Painting it back makes the block again
    map.paint_terrain(&[(0, 0)], Some(terrain)).unwrap();
    assert_eq!(picture(&map, 4, 3), vec!["0 1 1 2", "3 4 4 5", "6 7 7 8"]);
    // ...and painting what's there already changes nothing
    assert_eq!(map.paint_terrain(&[(1, 1)], Some(terrain)), Ok(Vec::new()));

    // A tile set by hand keeps its place as long as it fits as well: a
    // second middle tile stays where it was put
    map.set_terrain_tile(terrain, 11, Some(TerrainTile::Fits(TileNeighbors::ALL)))
        .unwrap();
    map.set(2, 1, Some(11)).unwrap();
    map.paint_terrain(&[(4, 1)], Some(terrain)).unwrap();
    assert_eq!(map.get(2, 1), Some(11));
    // New cells get the lowest numbered tile that fits: a row below makes
    // the bottom row middles
    map.fill_rect_terrain((0, 3), (3, 3), Some(terrain))
        .unwrap();
    assert_eq!(
        picture(&map, 5, 4)[1..].to_vec(),
        vec!["3 4 11 4 10", "3 4 4 5 .", "6 7 7 8 ."]
    );
}

#[test]
fn test_terrains_only_fit_to_their_own_tiles() {
    let mut map = tilemap();
    let ground = ground(&mut map);
    let water = map.add_terrain("water").unwrap();
    // Water: tiles 20 (on its own) and 21 (with water on its left)
    map.set_terrain_tile(water, 20, Some(TerrainTile::Fits(TileNeighbors::NONE)))
        .unwrap();
    map.set_terrain_tile(water, 21, Some(TerrainTile::Fits(neighbors("left"))))
        .unwrap();
    map.fill_rect_terrain((0, 1), (0, 0), Some(ground)).unwrap();
    map.fill_rect_terrain((2, 3), (0, 0), Some(water)).unwrap();
    // Ground and water side by side don't join: the ground's right end
    // and the water's left are their ends
    assert_eq!(picture(&map, 4, 1), vec!["10 10 20 21"]);
    // (With only ends and lone tiles, a strip of ground is lone tiles)
    assert_eq!(map.get(2, 0), Some(20));

    // Painting water over ground fits the ground left alone
    map.paint_terrain(&[(1, 0)], Some(water)).unwrap();
    assert_eq!(picture(&map, 4, 1), vec!["10 20 21 21"]);

    // A tile is one terrain's at most: given to water, ground loses it
    map.set_terrain_tile(water, 10, Some(TerrainTile::Joins))
        .unwrap();
    assert_eq!(map.tile_terrain(10), Some((water, TerrainTile::Joins)));
    map.set_terrain_tile(water, 10, None).unwrap();
    assert_eq!(map.tile_terrain(10), None);
}

#[test]
fn test_terrain_buckets_and_rectangles() {
    let mut map = tilemap();
    let terrain = ground(&mut map);
    // A ring of brick (tile 30) with empty cells inside
    map.fill_rect((0, 4), (0, 4), Some(30)).unwrap();
    map.fill_rect((1, 3), (1, 3), None).unwrap();
    let changed = map.flood_fill_terrain(2, 2, Some(terrain)).unwrap();
    assert_eq!(changed.len(), 9, "the empty cells inside");
    assert_eq!(
        picture(&map, 5, 5)[1..4].to_vec(),
        vec!["30 0 1 2 30", "30 3 4 5 30", "30 6 7 8 30"]
    );
    // The bucket fills a terrain's cells, whatever their tiles: emptying
    // the ground leaves the ring
    let emptied = map.flood_fill_terrain(1, 1, None).unwrap();
    assert_eq!(emptied.len(), 9);
    assert_eq!(map.tile_count(), 16);
    assert_eq!(map.flood_fill_terrain(9, 9, Some(terrain)), Ok(Vec::new()));

    // Emptying a rectangle reaches only the grid; painting one larger than
    // a tilemap can be changes nothing
    assert_eq!(
        map.fill_rect_terrain((-50, 50), (-50, 50), None)
            .unwrap()
            .len(),
        16
    );
    let side = MAX_TILEMAP_SIDE as i32;
    assert!(
        map.fill_rect_terrain((0, side), (0, 0), Some(terrain))
            .is_err()
    );
    assert_eq!(map.tile_count(), 0);
}

#[test]
fn test_terrains_are_named_and_kept_in_scene_files() {
    let mut map = tilemap();
    // Painting needs a terrain with tiles
    assert!(map.paint_terrain(&[(0, 0)], Some(0)).is_err());
    let terrain = map.add_terrain("grass").unwrap();
    assert!(
        map.paint_terrain(&[(0, 0)], Some(terrain)).is_err(),
        "no tiles yet"
    );
    assert!(map.add_terrain("grass").is_err(), "taken");
    assert!(map.add_terrain("  ").is_err(), "blank");
    assert!(map.add_terrain(&"x".repeat(65)).is_err(), "too long");
    let all = Some(TerrainTile::Fits(TileNeighbors::ALL));
    assert!(map.set_terrain_tile(5, 0, all).is_err());
    assert!(map.set_terrain_tile(terrain, u32::MAX, all).is_err());
    // A tile joining it isn't enough to paint with
    map.set_terrain_tile(terrain, 9, Some(TerrainTile::Joins))
        .unwrap();
    assert!(map.paint_terrain(&[(0, 0)], Some(terrain)).is_err());
    map.set_terrain_tile(terrain, 7, Some(TerrainTile::Fits(neighbors("left right"))))
        .unwrap();
    let dirt = map.add_terrain("dirt").unwrap();
    assert!(map.rename_terrain(dirt, "grass").is_err(), "taken");
    map.rename_terrain(dirt, "mud").unwrap();
    map.rename_terrain(dirt, "mud").unwrap();
    assert_eq!(map.terrains()[dirt].name(), "mud");
    map.set(0, 0, Some(7)).unwrap();

    // Scene files list the terrains, and each tile's neighbors by name
    let json = serde_json::to_value(&map).unwrap();
    assert_eq!(
        json["terrains"],
        serde_json::json!([
            {"name": "grass", "tiles": {"7": ["right", "left"]}, "joining": [9]},
            {"name": "mud", "tiles": {}},
        ])
    );
    let loaded: Tilemap = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(loaded, map);
    // A file a person wrote may have mistakes
    for (path, value) in [
        ("/terrains/0/tiles/7", serde_json::json!(["sideways"])),
        ("/terrains/1/name", serde_json::json!("grass")),
        ("/terrains/1/name", serde_json::json!("")),
        ("/terrains/1/tiles", serde_json::json!({"7": []})),
        ("/terrains/0/joining", serde_json::json!([7])),
    ] {
        let mut bad = json.clone();
        *bad.pointer_mut(path).unwrap() = value.clone();
        assert!(
            serde_json::from_value::<Tilemap>(bad).is_err(),
            "{} = {}",
            path,
            value
        );
    }
    let mut many = json.clone();
    many["terrains"] = serde_json::Value::Array(
        (0..=MAX_TERRAINS)
            .map(|n| serde_json::json!({"name": n.to_string()}))
            .collect(),
    );
    assert!(serde_json::from_value::<Tilemap>(many).is_err());

    // Removing a terrain leaves the cells with their tiles
    assert!(map.remove_terrain(terrain));
    assert!(!map.remove_terrain(5));
    assert_eq!(map.terrain_index("mud"), Some(0));
    assert_eq!(map.get(0, 0), Some(7));
    let json = serde_json::to_value(&map).unwrap();
    map.remove_terrain(0);
    let json_without = serde_json::to_value(&map).unwrap();
    assert!(json.get("terrains").is_some() && json_without.get("terrains").is_none());
}

#[test]
fn test_patterns_fill_rectangles_and_regions() {
    let mut map = tilemap();
    // A 2 x 2 pattern repeated from (1, 1)
    let pattern = |column: i32, row: i32| {
        Some((column - 1).rem_euclid(2) as u32 + 10 * (row - 1).rem_euclid(2) as u32)
    };
    let changed = map.fill_rect_with((1, 3), (1, 2), pattern).unwrap();
    assert_eq!(changed.len(), 6);
    assert_eq!(
        picture(&map, 4, 3),
        vec![". . . .", ". 0 1 0", ". 10 11 10"]
    );
    // Cells holding what they get already don't change
    assert_eq!(
        map.fill_rect_with((1, 1), (1, 1), |_, _| Some(0)),
        Ok(Vec::new())
    );
    // Too large, or too large a tile: nothing changes
    let side = MAX_TILEMAP_SIDE as i32;
    assert!(
        map.fill_rect_with((0, side), (0, 0), |_, _| Some(1))
            .is_err()
    );
    assert!(
        map.fill_rect_with((5, 6), (0, 0), |_, _| Some(u32::MAX))
            .is_err()
    );
    assert_eq!(
        (map.tile_count(), map.grid_bounds()),
        (6, Some(((1, 1), (3, 2))))
    );

    // A bucket with a pattern: the cells holding 0 connected to (1, 1)
    map.set(1, 2, Some(0)).unwrap();
    let changed = map
        .flood_fill_with(1, 1, |column, row| Some(100 + (column + row) as u32))
        .unwrap();
    assert_eq!(changed, vec![(1, 1), (1, 2)], "the cell clicked first");
    assert_eq!(
        picture(&map, 4, 3)[1..].to_vec(),
        vec![". 102 1 0", ". 103 11 10"]
    );
}

#[test]
fn test_joining_tiles_count_as_the_terrain_and_stay() {
    let mut map = tilemap();
    let terrain = ground(&mut map);
    // A slope (tile 20) placed by hand at the block's top-left corner,
    // joining the ground
    map.set_terrain_tile(terrain, 20, Some(TerrainTile::Joins))
        .unwrap();
    map.fill_rect_terrain((0, 3), (0, 2), Some(terrain))
        .unwrap();
    map.set(0, 0, Some(20)).unwrap();
    map.paint_terrain(&[(4, 2)], None).unwrap();
    // Fitted again, the block is whole around the slope, which stays
    let cells: Vec<(i32, i32)> = map.tiles().map(|(cell, _)| cell).collect();
    map.paint_terrain(&cells, Some(terrain)).unwrap();
    assert_eq!(picture(&map, 4, 3), vec!["20 1 1 2", "3 4 4 5", "6 7 7 8"]);
    // Next to an empty corner instead, the cell below shows an edge
    map.paint_terrain(&[(0, 0)], None).unwrap();
    assert_eq!(picture(&map, 4, 2), vec![". 0 1 2", "0 9 4 5"]);
    // Painting the terrain over a joining tile keeps it; the eraser and
    // other terrains replace it
    map.set(0, 0, Some(20)).unwrap();
    assert_eq!(
        map.paint_terrain(&[(0, 0)], Some(terrain)).unwrap().len(),
        3
    );
    assert_eq!(map.get(0, 0), Some(20));
    // (The bucket spreads through it like the terrain's other tiles)
    assert_eq!(map.flood_fill_terrain(0, 0, None).unwrap().len(), 12);
}

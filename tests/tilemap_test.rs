//! Tilemaps: the grid of tiles, and how scene files store it.

use rust_2d_game_engine::scene::{
    Entity, MAX_TILEMAP_COORDINATE, MAX_TILEMAP_SIDE, TileAnimation, TileCollision, Tilemap,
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

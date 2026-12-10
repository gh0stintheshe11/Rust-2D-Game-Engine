//! Shadows: entities and tilemaps with [`CASTS_SHADOW`] block the 2D
//! lights (see [`super::effects`]), which then light only what they reach.
//!
//! An occluder is a convex shape: a sprite's rectangle (its size as
//! [`entity_size`] says, turned with it), a tilemap's solid tiles and
//! slopes. The occluder itself is lit; its shadow falls behind it: only its
//! edges facing away from a light block it (back faces), so a crate is lit
//! on the side toward a lantern, and of a mass of ground tiles, the top row.
//!
//! A light's lit area is its visibility polygon among those edges, worked
//! out on the CPU each frame ([`visibility`], a sweep over the edges' ends
//! by angle), in viewport points like the render queue; the GPU renderer
//! draws the light over that polygon instead of its whole square.

use super::{Light, RenderEngine, parallax};
use crate::scene::{Entity, ParentCache, Scene, TileCollision, entity_size};

/// The Boolean attribute making an entity's sprite, or a tilemap's solid
/// tiles and slopes, block lights.
pub const CASTS_SHADOW: &str = "casts_shadow";

/// Radians either side of an edge's end that rays pass: one ray grazes the
/// corner, one stops at it, one goes past it.
const GRAZE: f32 = 1e-4;

/// An edge of an occluder on screen, from `a` to `b` going clockwise around
/// it (+y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Edge {
    pub a: (f32, f32),
    pub b: (f32, f32),
}

impl Edge {
    /// How far its outward side points away from `point` (times its
    /// length): above 0 when the edge faces away from it. Edges of polygons
    /// clockwise on screen have their outward side at `(dy, -dx)`.
    fn away_from(&self, point: (f32, f32)) -> f32 {
        let (dx, dy) = (self.b.0 - self.a.0, self.b.1 - self.a.1);
        (self.a.0 - point.0) * dy - (self.a.1 - point.1) * dx
    }

    /// Whether the edge faces away from `point`.
    fn faces_away(&self, point: (f32, f32)) -> bool {
        self.away_from(point) > 0.0
    }
}

/// A convex occluder on screen: its corners, clockwise (+y down).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Occluder {
    pub corners: Vec<(f32, f32)>,
}

impl Occluder {
    fn edges(&self) -> impl Iterator<Item = Edge> + '_ {
        let count = self.corners.len();
        (0..count).map(move |index| Edge {
            a: self.corners[index],
            b: self.corners[(index + 1) % count],
        })
    }

    /// Whether `point` is inside (or on its edge): every edge faces away
    /// from it.
    fn contains(&self, point: (f32, f32)) -> bool {
        self.corners.len() >= 3 && self.edges().all(|edge| edge.away_from(point) >= 0.0)
    }

    /// Whether it overlaps the box from `min` to `max`.
    fn overlaps(&self, min: (f32, f32), max: (f32, f32)) -> bool {
        let (mut low, mut high) = (
            (f32::INFINITY, f32::INFINITY),
            (f32::NEG_INFINITY, f32::NEG_INFINITY),
        );
        for &(x, y) in &self.corners {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        low.0 <= max.0 && high.0 >= min.0 && low.1 <= max.1 && high.1 >= min.1
    }
}

/// A sprite occluder's rectangle on screen: the entity's size, at its
/// top-left corner `screen` (where it's drawn), turned by `rotation`
/// radians around its middle, `zoom` screen points per world unit.
fn rectangle(screen: (f32, f32), size: (f32, f32), rotation: f32, zoom: f32) -> Occluder {
    let (half_w, half_h) = (size.0 * zoom / 2.0, size.1 * zoom / 2.0);
    let middle = (screen.0 + half_w, screen.1 + half_h);
    let (sin, cos) = rotation.sin_cos();
    let corners = [
        (-half_w, -half_h),
        (half_w, -half_h),
        (half_w, half_h),
        (-half_w, half_h),
    ]
    .map(|(x, y)| (middle.0 + x * cos - y * sin, middle.1 + x * sin + y * cos));
    Occluder {
        corners: corners.to_vec(),
    }
}

/// Merge collinear edges that touch, end to end, along the same
/// horizontal or vertical line and facing the same way: the edges of a
/// tilemap's row of tiles, one edge instead of one a tile.
fn merge_straight(edges: Vec<Edge>) -> Vec<Edge> {
    // Each axis-aligned edge as (horizontal, line, facing, from, to)
    let mut straight = Vec::new();
    let mut others = Vec::new();
    for edge in edges {
        if edge.a.1 == edge.b.1 {
            straight.push((
                true,
                edge.a.1,
                edge.b.0 > edge.a.0,
                edge.a.0.min(edge.b.0),
                edge.a.0.max(edge.b.0),
            ));
        } else if edge.a.0 == edge.b.0 {
            straight.push((
                false,
                edge.a.0,
                edge.b.1 > edge.a.1,
                edge.a.1.min(edge.b.1),
                edge.a.1.max(edge.b.1),
            ));
        } else {
            others.push(edge);
        }
    }
    straight.sort_by(|a, b| {
        (a.0, a.2)
            .cmp(&(b.0, b.2))
            .then(a.1.total_cmp(&b.1))
            .then(a.3.total_cmp(&b.3))
    });
    let mut merged: Vec<(bool, f32, bool, f32, f32)> = Vec::with_capacity(straight.len());
    for edge in straight {
        match merged.last_mut() {
            Some(last)
                if (last.0, last.1, last.2) == (edge.0, edge.1, edge.2) && edge.3 <= last.4 =>
            {
                last.4 = last.4.max(edge.4);
            }
            _ => merged.push(edge),
        }
    }
    others.extend(
        merged
            .into_iter()
            .map(|(horizontal, line, forward, from, to)| {
                let (start, end) = if forward { (from, to) } else { (to, from) };
                if horizontal {
                    Edge {
                        a: (start, line),
                        b: (end, line),
                    }
                } else {
                    Edge {
                        a: (line, start),
                        b: (line, end),
                    }
                }
            }),
    );
    others
}

/// A direction's angle, but cheaper: from 0 (along +x) to 4, growing with
/// the angle (from +x toward +y), half a turn apart for opposite
/// directions. Enough to sort directions, without trigonometry.
fn pseudo_angle((x, y): (f32, f32)) -> f32 {
    let along = x / (x.abs() + y.abs());
    if y < 0.0 { 3.0 + along } else { 1.0 - along }
}

/// The part of the plane a light at `center` sees within the square
/// `radius` around it, among `edges` (on screen): the corners of its
/// outline, by angle around the center. A sweep: rays from the center to
/// every edge's ends (and just past them, either side), each stopped by the
/// nearest edge across its way. Edges entirely beyond `radius` are left
/// out: the light doesn't reach there, so the outline is right only within
/// `radius`.
pub(super) fn visibility(center: (f32, f32), radius: f32, edges: &[Edge]) -> Vec<(f32, f32)> {
    let r = radius;
    let relative = |p: (f32, f32)| (p.0 - center.0, p.1 - center.1);
    let within = |a: (f32, f32), b: (f32, f32)| {
        // The edge's nearest point to the center
        let edge = (b.0 - a.0, b.1 - a.1);
        let length = edge.0 * edge.0 + edge.1 * edge.1;
        let along = if length > 0.0 {
            (-(a.0 * edge.0 + a.1 * edge.1) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let nearest = (a.0 + edge.0 * along, a.1 + edge.1 * along);
        nearest.0 * nearest.0 + nearest.1 * nearest.1 <= r * r
    };
    let mut segments: Vec<((f32, f32), (f32, f32))> = edges
        .iter()
        .map(|edge| (relative(edge.a), relative(edge.b)))
        .filter(|&(a, b)| within(a, b))
        .collect();
    // The square around the light: every ray stops at it at the latest
    let square = [(-r, -r), (r, -r), (r, r), (-r, r)];
    for index in 0..4 {
        segments.push((square[index], square[(index + 1) % 4]));
    }

    let wrap = |angle: f32| {
        if angle >= 4.0 {
            angle - 4.0
        } else if angle < 0.0 {
            angle + 4.0
        } else {
            angle
        }
    };
    let (sin, cos) = GRAZE.sin_cos();
    let turned = |(x, y): (f32, f32), sin: f32| (x * cos - y * sin, x * sin + y * cos);

    // Each segment's span of (pseudo) angles, split where it crosses 0, and
    // the rays: toward each end, and grazing it either side
    let mut spans: Vec<(f32, f32, usize)> = Vec::with_capacity(segments.len() + 4);
    let mut rays: Vec<(f32, (f32, f32))> = Vec::with_capacity(segments.len() * 6);
    for (index, &(a, b)) in segments.iter().enumerate() {
        let (from, to) = (pseudo_angle(a), pseudo_angle(b));
        let mut turn = to - from;
        if turn > 2.0 {
            turn -= 4.0;
        } else if turn <= -2.0 {
            turn += 4.0;
        }
        let (low, high) = if turn >= 0.0 {
            (from, from + turn)
        } else {
            (to, to - turn)
        };
        if high > 4.0 {
            spans.push((low, 4.0, index));
            spans.push((0.0, high - 4.0, index));
        } else {
            spans.push((low, high, index));
        }
        for end in [a, b] {
            let length = end.0.hypot(end.1);
            if length <= 0.0 {
                continue;
            }
            let direction = (end.0 / length, end.1 / length);
            for direction in [turned(direction, -sin), direction, turned(direction, sin)] {
                rays.push((wrap(pseudo_angle(direction)), direction));
            }
        }
    }
    rays.sort_by(|a, b| a.0.total_cmp(&b.0));
    rays.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-7);
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut outline = Vec::with_capacity(rays.len());
    let mut active: Vec<(f32, usize)> = Vec::new();
    let mut next_span = 0;
    for (angle, direction) in rays {
        while next_span < spans.len() && spans[next_span].0 <= angle + 1e-6 {
            active.push((spans[next_span].1, spans[next_span].2));
            next_span += 1;
        }
        active.retain(|(high, _)| *high >= angle - 1e-6);
        let mut nearest = r * std::f32::consts::SQRT_2;
        for &(_, index) in &active {
            let (a, b) = segments[index];
            let edge = (b.0 - a.0, b.1 - a.1);
            let across = direction.0 * edge.1 - direction.1 * edge.0;
            if across.abs() < 1e-12 {
                continue;
            }
            let distance = (a.0 * edge.1 - a.1 * edge.0) / across;
            let along = (a.0 * direction.1 - a.1 * direction.0) / across;
            if distance >= 0.0 && (-1e-5..=1.0 + 1e-5).contains(&along) && distance < nearest {
                nearest = distance;
            }
        }
        outline.push((
            center.0 + direction.0 * nearest,
            center.1 + direction.1 * nearest,
        ));
    }
    outline
}

impl RenderEngine {
    /// The scene's occluders (see [`CASTS_SHADOW`]): its sprites', on screen
    /// where they're drawn, and its tilemaps, whose tiles are worked out
    /// light by light ([`tile_occluders`](Self::tile_occluders)).
    pub(super) fn occluders<'a>(
        &self,
        scene: &'a Scene,
        scroll: Option<(f32, f32)>,
    ) -> (Vec<Occluder>, Vec<&'a Entity>) {
        let mut parents = ParentCache::default();
        let mut sprites = Vec::new();
        let mut tilemaps = Vec::new();
        for entity in scene.entities.values() {
            if entity.get_bool(CASTS_SHADOW) != Some(true)
                || !scene.is_visible_cached(entity, &mut parents)
            {
                continue;
            }
            if entity.tilemap.is_some() {
                tilemaps.push(entity);
                continue;
            }
            let Some(size) = entity_size(entity) else {
                continue;
            };
            let world = scene.world_transform_cached(entity, &mut parents);
            let shift = scroll.map_or((0.0, 0.0), |scroll| {
                parallax::parallax_shift(scene, entity, scroll)
            });
            let screen = self
                .camera
                .world_to_screen((world.x + shift.0, world.y + shift.1));
            sprites.push(rectangle(
                screen,
                size,
                world.rotation.to_radians(),
                self.camera.zoom,
            ));
        }
        (sprites, tilemaps)
    }

    /// Add the edges of a tilemap occluder's tiles inside the box from `min`
    /// to `max` (viewport points) that block a light at `center`: of the
    /// solid tiles it falls on (exposed: a side toward it open), the edges
    /// facing away from it, but not those between two such tiles, which
    /// would shade one another's corners; and the slopes' edges facing away
    /// from it. A tile the light is inside doesn't block it.
    fn tile_edges(
        &self,
        scene: &Scene,
        entity: &Entity,
        scroll: Option<(f32, f32)>,
        center: (f32, f32),
        (min, max): ((f32, f32), (f32, f32)),
        edges: &mut Vec<Edge>,
    ) {
        let Some(tilemap) = &entity.tilemap else {
            return;
        };
        let world = scene.world_transform_of(entity);
        let shift = scroll.map_or((0.0, 0.0), |scroll| {
            parallax::parallax_shift(scene, entity, scroll)
        });
        let origin = (world.x + shift.0, world.y + shift.1);
        let (first, last) = (
            tilemap.cell_at(origin, self.camera.screen_to_world(min)),
            tilemap.cell_at(origin, self.camera.screen_to_world(max)),
        );
        let tile = (tilemap.tile_size.0 as f32, tilemap.tile_size.1 as f32);
        // Where columns and rows start on screen
        let column_x = |column: i32| {
            self.camera
                .world_to_screen((origin.0 + column as f32 * tile.0, 0.0))
                .0
        };
        let row_y = |row: i32| {
            self.camera
                .world_to_screen((0.0, origin.1 + row as f32 * tile.1))
                .1
        };
        let solid = |column: i32, row: i32| {
            tilemap
                .get(column, row)
                .is_some_and(|number| tilemap.tile_collision(number) == TileCollision::Solid)
        };
        // A side toward the light open: top, right, bottom or left
        let exposed = |column: i32, row: i32| {
            (center.1 < row_y(row) && !solid(column, row - 1))
                || (center.0 > column_x(column + 1) && !solid(column + 1, row))
                || (center.1 > row_y(row + 1) && !solid(column, row + 1))
                || (center.0 < column_x(column) && !solid(column - 1, row))
        };
        for ((column, row), number) in tilemap.tiles_in((first.0, last.0), (first.1, last.1)) {
            let collision = tilemap.tile_collision(number);
            if matches!(collision, TileCollision::OneWay | TileCollision::Passable) {
                continue;
            }
            // In the dark: the tiles toward the light block it already
            let is_solid = collision == TileCollision::Solid;
            if is_solid && !exposed(column, row) {
                continue;
            }
            // (Shapes have four corners at most)
            let shape = collision.shape();
            let mut corners = [(0.0, 0.0); 4];
            for (corner, &(x, y)) in corners.iter_mut().zip(shape) {
                *corner = self.camera.world_to_screen((
                    origin.0 + (column as f32 + x) * tile.0,
                    origin.1 + (row as f32 + y) * tile.1,
                ));
            }
            let corners = &corners[..shape.len()];
            let edge = |index: usize| Edge {
                a: corners[index],
                b: corners[(index + 1) % corners.len()],
            };
            let away = |index: usize| edge(index).away_from(center);
            if (0..corners.len()).all(|index| away(index) >= 0.0) {
                continue;
            }
            // A solid tile's sides, in its shape's order: top, right,
            // bottom, left
            let across = [
                (column, row - 1),
                (column + 1, row),
                (column, row + 1),
                (column - 1, row),
            ];
            edges.extend(
                (0..corners.len())
                    .filter(|&index| away(index) > 0.0)
                    .filter(|&index| {
                        let (column, row) = across[index];
                        !(is_solid && solid(column, row) && exposed(column, row))
                    })
                    .map(edge),
            );
        }
    }

    /// Where each light reaches, among the scene's occluders: its outline,
    /// for the lights an occluder's edge blocks (see [`Light::outline`]).
    pub(super) fn cast_shadows(
        &self,
        scene: &Scene,
        scroll: Option<(f32, f32)>,
        lights: &mut [Light],
    ) {
        let (sprites, tilemaps) = self.occluders(scene, scroll);
        if sprites.is_empty() && tilemaps.is_empty() {
            return;
        }
        let mut edges = Vec::new();
        for light in lights {
            let (center, radius) = (light.center, light.radius);
            if !(radius > 0.0 && radius.is_finite()) {
                continue;
            }
            let min = (center.0 - radius, center.1 - radius);
            let max = (center.0 + radius, center.1 + radius);
            // What faces away from the light, but not what it's inside of
            edges.clear();
            for occluder in &sprites {
                if occluder.overlaps(min, max) && !occluder.contains(center) {
                    edges.extend(occluder.edges().filter(|edge| edge.faces_away(center)));
                }
            }
            for tilemap in &tilemaps {
                self.tile_edges(scene, tilemap, scroll, center, (min, max), &mut edges);
            }
            if edges.is_empty() {
                continue;
            }
            let merged = merge_straight(std::mem::take(&mut edges));
            light.outline = Some(visibility(center, radius, &merged));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `point` is inside the polygon `outline` (any winding).
    fn inside(outline: &[(f32, f32)], point: (f32, f32)) -> bool {
        let mut crossings = 0;
        for index in 0..outline.len() {
            let (a, b) = (outline[index], outline[(index + 1) % outline.len()]);
            if (a.1 > point.1) != (b.1 > point.1) {
                let x = a.0 + (point.1 - a.1) / (b.1 - a.1) * (b.0 - a.0);
                if x > point.0 {
                    crossings += 1;
                }
            }
        }
        crossings % 2 == 1
    }

    fn square(x: f32, y: f32, side: f32) -> Occluder {
        Occluder {
            corners: vec![(x, y), (x + side, y), (x + side, y + side), (x, y + side)],
        }
    }

    #[test]
    fn test_edges_facing_away_and_inside() {
        let crate_ = square(10.0, -5.0, 10.0);
        let away: Vec<Edge> = crate_
            .edges()
            .filter(|edge| edge.faces_away((0.0, 0.0)))
            .collect();
        // From the left: its right edge, and its top and bottom
        assert_eq!(away.len(), 3);
        assert!(!away.contains(&Edge {
            a: (10.0, 5.0),
            b: (10.0, -5.0)
        }));
        assert!(crate_.contains((15.0, 0.0)) && !crate_.contains((0.0, 0.0)));
    }

    #[test]
    fn test_light_stops_behind_an_occluder_which_is_lit() {
        let crate_ = square(10.0, -5.0, 10.0);
        let edges: Vec<Edge> = crate_
            .edges()
            .filter(|edge| edge.faces_away((0.0, 0.0)))
            .collect();
        let outline = visibility((0.0, 0.0), 100.0, &edges);
        assert!(inside(&outline, (15.0, 0.0)), "the crate is lit");
        assert!(inside(&outline, (5.0, 0.0)) && inside(&outline, (-50.0, 0.0)));
        assert!(!inside(&outline, (40.0, 0.0)), "behind it, dark");
        assert!(!inside(&outline, (90.0, 10.0)), "its shadow widens");
        assert!(inside(&outline, (40.0, 30.0)), "beside the shadow, lit");
        assert!(inside(&outline, (95.0, 95.0)) && !inside(&outline, (105.0, 0.0)));
    }

    #[test]
    fn test_tile_rows_merge_into_one_edge() {
        let row: Vec<Edge> = (0..4)
            .map(|column| Edge {
                a: (column as f32 * 32.0, 64.0),
                b: ((column + 1) as f32 * 32.0, 64.0),
            })
            .chain([Edge {
                a: (0.0, 0.0),
                b: (5.0, 5.0),
            }])
            .collect();
        let merged = merge_straight(row);
        assert_eq!(merged.len(), 2);
        assert!(merged.contains(&Edge {
            a: (0.0, 64.0),
            b: (128.0, 64.0)
        }));
        // Facing the other way, or apart: not merged
        let apart = merge_straight(vec![
            Edge {
                a: (0.0, 0.0),
                b: (32.0, 0.0),
            },
            Edge {
                a: (64.0, 0.0),
                b: (32.0, 0.0),
            },
            Edge {
                a: (64.0, 0.0),
                b: (96.0, 0.0),
            },
        ]);
        assert_eq!(apart.len(), 3);
    }

    #[test]
    fn test_a_turned_rectangle() {
        let turned = rectangle((0.0, 0.0), (20.0, 10.0), std::f32::consts::FRAC_PI_2, 2.0);
        // 40 x 20 on screen around (20, 10), turned a quarter
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4;
        assert!(
            close(turned.corners[0], (30.0, -10.0)),
            "{:?}",
            turned.corners
        );
        assert!(turned.contains((20.0, 25.0)) && !turned.contains((35.0, 10.0)));
    }
}

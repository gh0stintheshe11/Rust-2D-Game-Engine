//! Parallax layers and repeating sprites: backgrounds that move across the
//! screen slower than the scene as the camera moves (far away) or faster
//! (in front), and images repeated side by side across the view.
//!
//! An entity's [`PARALLAX`] attribute makes it a parallax layer. It's drawn
//! where it's placed while the scene's camera frame is where the scene
//! placed it ([`RenderEngine::set_parallax_origin`]); as the camera moves
//! away, it moves across the screen `parallax` times as far as the rest of
//! the scene. Its children move with it, unless they have a `parallax` of
//! their own. Only its drawing moves: physics and scripts see it where it's
//! placed.
//!
//! [`REPEAT_X`] and [`REPEAT_Y`] repeat a sprite side by side across the
//! view, horizontally and vertically: an endless background, or a floor of
//! one image.

use super::{Quad, RenderEngine, camera_frame};
use crate::scene::{AttributeValue, Entity, MAX_HIERARCHY_DEPTH, Scene};

/// The attribute making an entity a parallax layer: how far it moves across
/// the screen as the camera moves, compared with the rest of the scene. A
/// Float for both axes, or a Vector2 for each: 1 moves with the scene, 0.5
/// half as far (far away), 0 not at all (the sky), above 1 farther (in
/// front of the scene).
pub const PARALLAX: &str = "parallax";

/// A Boolean attribute repeating an entity's sprite side by side
/// horizontally, across the whole view.
pub const REPEAT_X: &str = "repeat_x";

/// A Boolean attribute repeating an entity's sprite side by side
/// vertically, across the whole view.
pub const REPEAT_Y: &str = "repeat_y";

/// Most copies of a repeated sprite drawn (a tiny image over a big view):
/// beyond, the copies around the middle of the view.
pub const MAX_REPEATS: i64 = 16_384;

/// An entity's own parallax factors, if it has a valid `parallax`.
fn own_parallax(entity: &Entity) -> Option<(f32, f32)> {
    let factors = match entity.attribute(PARALLAX)?.value {
        AttributeValue::Vector2(x, y) => (x, y),
        AttributeValue::Float(factor) => (factor, factor),
        AttributeValue::Integer(factor) => (factor as f32, factor as f32),
        _ => return None,
    };
    (factors.0.is_finite() && factors.1.is_finite()).then_some(factors)
}

/// An entity's parallax factors along x and y (see [`PARALLAX`]): its own,
/// or else its nearest parent's that has one; (1, 1), moving with the
/// scene, when none has.
pub fn parallax_of(scene: &Scene, entity: &Entity) -> (f32, f32) {
    let mut current = entity;
    for _ in 0..=MAX_HIERARCHY_DEPTH {
        if let Some(factors) = own_parallax(current) {
            return factors;
        }
        match scene.parent(current) {
            Some(parent) => current = parent,
            None => break,
        }
    }
    (1.0, 1.0)
}

/// How far, in the world, an entity is drawn from where it's placed, with
/// the camera frame `scroll` away from where the scene placed it.
pub(super) fn parallax_shift(scene: &Scene, entity: &Entity, scroll: (f32, f32)) -> (f32, f32) {
    let (x, y) = parallax_of(scene, entity);
    (scroll.0 * (1.0 - x), scroll.1 * (1.0 - y))
}

/// Whether an entity's sprite repeats horizontally and vertically (its
/// [`REPEAT_X`] and [`REPEAT_Y`]), its attributes read once.
pub(super) fn repeats(entity: &Entity) -> (bool, bool) {
    let mut repeat = (false, false);
    for attribute in entity.attributes.values() {
        match (attribute.name.as_str(), &attribute.value) {
            (REPEAT_X, AttributeValue::Boolean(on)) => repeat.0 = *on,
            (REPEAT_Y, AttributeValue::Boolean(on)) => repeat.1 = *on,
            _ => {}
        }
    }
    repeat
}

/// The copies along one axis, the first and the last (the sprite's own is
/// 0), of a sprite from `start`, `length` long, repeated side by side, that
/// cover `0..view`.
fn copies(start: f64, length: f64, view: f64) -> (i64, i64) {
    let first = (-start / length).floor();
    let last = (((view - start) / length).ceil() - 1.0).max(first);
    // (Far away or tiny, it's limited to MAX_REPEATS later)
    let whole = |copy: f64| copy.clamp(-1e15, 1e15) as i64;
    (whole(first), whole(last))
}

/// `keep` copies of `range` (first and last), around its middle.
fn around_middle(range: (i64, i64), keep: i64) -> (i64, i64) {
    let count = range.1 - range.0 + 1;
    if count <= keep {
        return range;
    }
    let first = range.0 + (count - keep) / 2;
    (first, first + keep - 1)
}

/// The quads of a sprite repeated side by side across a viewport of
/// `viewport` size, along the axes `repeat` says, given its own copy:
/// `rect` on screen (unturned; its size is negative along an axis it's
/// mirrored on), the part of its image `uv`, and its `tint`. None when no
/// copy is on screen (along an axis it doesn't repeat on, it's out of the
/// viewport).
pub(super) fn repeated_quads(
    rect: egui::Rect,
    uv: egui::Rect,
    tint: egui::Color32,
    repeat: (bool, bool),
    viewport: (f32, f32),
) -> Vec<Quad> {
    // Positive sizes, the image mirrored instead
    let mut uv = uv;
    if rect.width() < 0.0 {
        std::mem::swap(&mut uv.min.x, &mut uv.max.x);
    }
    if rect.height() < 0.0 {
        std::mem::swap(&mut uv.min.y, &mut uv.max.y);
    }
    let left = f64::from(rect.min.x.min(rect.max.x));
    let top = f64::from(rect.min.y.min(rect.max.y));
    let (width, height) = (
        f64::from(rect.width().abs()),
        f64::from(rect.height().abs()),
    );
    let (view_w, view_h) = (f64::from(viewport.0), f64::from(viewport.1));
    let along = |repeats: bool, start: f64, length: f64, view: f64| {
        if repeats && length.is_finite() && length > 0.0 {
            Some(copies(start, length, view))
        } else if start <= view && start + length >= 0.0 {
            // Its own copy only, on screen
            Some((0, 0))
        } else {
            None
        }
    };
    let (Some(mut columns), Some(mut rows)) = (
        along(repeat.0, left, width, view_w),
        along(repeat.1, top, height, view_h),
    ) else {
        return Vec::new();
    };
    let count = |(first, last): (i64, i64)| last - first + 1;
    if count(columns).saturating_mul(count(rows)) > MAX_REPEATS {
        // Each axis keeps as many as the square root of the most, or more
        // where the other has fewer
        let side = (MAX_REPEATS as f64).sqrt() as i64;
        let keep = count(columns).min(side.max(MAX_REPEATS / count(rows)));
        columns = around_middle(columns, keep);
        rows = around_middle(rows, count(rows).min(MAX_REPEATS / keep));
    }
    // Edges worked out the same way for neighbours, so no seam opens
    // between them
    let edge = |start: f64, length: f64, copy: i64| (start + copy as f64 * length) as f32;
    let mut quads = Vec::with_capacity((count(columns) * count(rows)) as usize);
    for row in rows.0..=rows.1 {
        let (y0, y1) = (edge(top, height, row), edge(top, height, row + 1));
        for column in columns.0..=columns.1 {
            quads.push(Quad {
                rect: egui::Rect::from_min_max(
                    egui::pos2(edge(left, width, column), y0),
                    egui::pos2(edge(left, width, column + 1), y1),
                ),
                uv,
                color: tint,
            });
        }
    }
    quads
}

impl RenderEngine {
    /// Where the scene placed its camera frame, its top-left corner in the
    /// world: parallax layers (see [`PARALLAX`]) are drawn where they're
    /// placed while the frame is there, and move as it moves away. `None`,
    /// the default (the editor's view of a scene): they're always drawn
    /// where they're placed.
    pub fn set_parallax_origin(&mut self, origin: Option<(f32, f32)>) {
        self.parallax_origin = origin;
    }

    /// How far the scene's camera frame is from the parallax origin, when
    /// it's elsewhere.
    pub(super) fn parallax_scroll(&self, scene: &Scene) -> Option<(f32, f32)> {
        let origin = self.parallax_origin?;
        let frame = camera_frame(scene)?;
        let scroll = (frame.world_min.0 - origin.0, frame.world_min.1 - origin.1);
        (scroll != (0.0, 0.0) && scroll.0.is_finite() && scroll.1.is_finite()).then_some(scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: egui::Color32 = egui::Color32::WHITE;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    #[test]
    fn test_copies_cover_the_view_and_no_more() {
        assert_eq!(copies(10.0, 100.0, 250.0), (-1, 2));
        assert_eq!(copies(0.0, 100.0, 200.0), (0, 1));
        assert_eq!(copies(-250.0, 100.0, 100.0), (2, 3));
        assert_eq!(copies(500.0, 100.0, 300.0), (-5, -3));
    }

    #[test]
    fn test_repeated_quads_tile_the_view_seamlessly() {
        let uv = super::super::FULL_UV;
        let quads = repeated_quads(
            rect(10.0, 50.0, 100.0, 40.0),
            uv,
            WHITE,
            (true, false),
            (250.0, 200.0),
        );
        let lefts: Vec<f32> = quads.iter().map(|quad| quad.rect.min.x).collect();
        assert_eq!(lefts, [-90.0, 10.0, 110.0, 210.0]);
        for pair in quads.windows(2) {
            assert_eq!(pair[0].rect.max.x, pair[1].rect.min.x, "no seam");
        }
        assert!(
            quads
                .iter()
                .all(|quad| quad.rect.min.y == 50.0 && quad.rect.max.y == 90.0)
        );

        // Off screen along the axis it doesn't repeat on: none
        let below = repeated_quads(
            rect(10.0, 300.0, 100.0, 40.0),
            uv,
            WHITE,
            (true, false),
            (250.0, 200.0),
        );
        assert!(below.is_empty());

        // Both ways: a grid
        let grid = repeated_quads(
            rect(0.0, 0.0, 100.0, 100.0),
            uv,
            WHITE,
            (true, true),
            (250.0, 150.0),
        );
        assert_eq!(grid.len(), 3 * 2);

        // Mirrored (a negative size): the image is, the quads aren't
        let mirrored = repeated_quads(
            rect(110.0, 0.0, -100.0, 40.0),
            uv,
            WHITE,
            (true, false),
            (250.0, 200.0),
        );
        assert!(mirrored.iter().all(|quad| quad.rect.width() == 100.0));
        assert!(
            mirrored
                .iter()
                .all(|quad| quad.uv.min.x == 1.0 && quad.uv.max.x == 0.0)
        );
        assert_eq!(mirrored[0].rect.min.x, -90.0);
    }

    #[test]
    fn test_tiny_repeated_sprites_are_limited() {
        let uv = super::super::FULL_UV;
        let tiny = repeated_quads(
            rect(0.0, 0.0, 0.01, 0.01),
            uv,
            WHITE,
            (true, true),
            (1920.0, 1080.0),
        );
        assert!(
            tiny.len() as i64 <= MAX_REPEATS && tiny.len() > 10_000,
            "{}",
            tiny.len()
        );
        // Around the middle of the view
        let middle = tiny[tiny.len() / 2].rect.center();
        assert!(
            (middle.x - 960.0).abs() < 5.0 && (middle.y - 540.0).abs() < 5.0,
            "{:?}",
            middle
        );
        let strip = repeated_quads(
            rect(0.0, 0.0, 0.01, 10.0),
            uv,
            WHITE,
            (true, false),
            (1920.0, 1080.0),
        );
        assert_eq!(strip.len() as i64, MAX_REPEATS);
        let zero = repeated_quads(
            rect(0.0, 0.0, 0.0, 10.0),
            uv,
            WHITE,
            (true, false),
            (1920.0, 1080.0),
        );
        assert_eq!(zero.len(), 1, "a sprite of no width isn't repeated");
    }
}

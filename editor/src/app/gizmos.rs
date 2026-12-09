//! The selected entity's handles in the viewport: its outline, turned with
//! it, a handle above it that turns it around its middle, and one at its
//! bottom-right corner that scales its sprite around its middle.

use eframe::egui;
use uuid::Uuid;

/// The selection outline's color.
pub(super) const SELECTION_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 200, 0);

/// How far above the outline the rotation handle is, in screen pixels.
const ROTATE_HANDLE_GAP: f32 = 24.0;

/// Radius of the rotation handle and half the side of the scale handle,
/// in screen pixels.
const HANDLE_SIZE: f32 = 5.0;

/// How near the pointer must be to a handle to grab it, in screen pixels.
const HANDLE_REACH: f32 = 9.0;

/// Holding Shift turns by steps of this many degrees.
pub(super) const ROTATION_STEP: f32 = 15.0;

/// The smallest scale a handle gives a sprite.
const MIN_SCALE: f32 = 0.01;

/// What a drag in the viewport does.
#[derive(Clone, Debug)]
pub(crate) enum ViewportDrag {
    /// Moves entities (the selection's, but those under another), each
    /// keeping the pointer's offset from its top-left corner, in world
    /// units. The first is the one grabbed, which the grid snaps; the others
    /// follow it.
    Move { moving: Vec<(Uuid, (f32, f32))> },
    /// Selects what a box dragged from `from` (on screen) touches
    Select { from: egui::Pos2 },
    /// Turns an entity around its middle (`center`, on screen): its world
    /// rotation and the pointer's angle around the middle when the drag
    /// began
    Rotate {
        entity: Uuid,
        center: egui::Pos2,
        start_rotation: f32,
        start_angle: f32,
    },
    /// Scales a sprite around its middle (`center`, on screen; `world_center`
    /// in the world): its rotation (radians), scale and size in image
    /// pixels, and where the pointer was in its frame, when the drag began
    Scale {
        entity: Uuid,
        center: egui::Pos2,
        world_center: (f32, f32),
        rotation: f32,
        start_scale: (f32, f32),
        pixel_size: (f32, f32),
        start_offset: egui::Vec2,
    },
    /// Moves a UI element: the pointer's offset from its top-left corner,
    /// in the camera frame's pixels
    MoveUi { entity: Uuid, grab: (f32, f32) },
    /// Sizes a UI element from its bottom-right corner: its size, and the
    /// pointer in the camera frame, when the drag began
    ResizeUi {
        entity: Uuid,
        start_size: (f32, f32),
        start_pointer: (f32, f32),
    },
}

impl ViewportDrag {
    /// The entity a handle drag turns or scales.
    pub(super) fn handled_entity(&self) -> Option<Uuid> {
        match self {
            ViewportDrag::Rotate { entity, .. } | ViewportDrag::Scale { entity, .. } => {
                Some(*entity)
            }
            ViewportDrag::Move { .. }
            | ViewportDrag::Select { .. }
            | ViewportDrag::MoveUi { .. }
            | ViewportDrag::ResizeUi { .. } => None,
        }
    }
}

/// A handle of the selected sprite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Handle {
    Rotate,
    Scale,
}

/// Where the selected entity and its handles are on screen.
pub(super) struct Gizmo {
    pub center: egui::Pos2,
    /// Radians
    pub rotation: f32,
    /// Top-left, top-right, bottom-right, bottom-left
    pub corners: [egui::Pos2; 4],
    /// The handles: only a sprite has them (not a tilemap or an emitter)
    pub handles: Option<(egui::Pos2, egui::Pos2)>,
}

/// Turn `v` by `angle` radians (clockwise on screen, +y being down).
fn turned(v: egui::Vec2, angle: f32) -> egui::Vec2 {
    let (sin, cos) = angle.sin_cos();
    egui::vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
}

impl Gizmo {
    /// The gizmo of what `rect` (on screen, before turning) shows, turned
    /// by `rotation` around its middle; `sprite` gives it handles.
    pub fn new(rect: egui::Rect, rotation: f32, sprite: bool) -> Self {
        let center = rect.center();
        let half = rect.size() / 2.0;
        let corners = [
            egui::vec2(-half.x, -half.y),
            egui::vec2(half.x, -half.y),
            egui::vec2(half.x, half.y),
            egui::vec2(-half.x, half.y),
        ]
        .map(|corner| center + turned(corner, rotation));
        let handles = sprite.then(|| {
            let rotate = center + turned(egui::vec2(0.0, -half.y - ROTATE_HANDLE_GAP), rotation);
            (rotate, corners[2])
        });
        Self {
            center,
            rotation,
            corners,
            handles,
        }
    }

    pub fn paint(&self, painter: &egui::Painter) {
        let stroke = egui::Stroke::new(2.0, SELECTION_COLOR);
        painter.add(egui::Shape::closed_line(self.corners.to_vec(), stroke));
        let Some((rotate, scale)) = self.handles else {
            return;
        };
        let top = self.corners[0].lerp(self.corners[1], 0.5);
        painter.line_segment([top, rotate], egui::Stroke::new(1.0, SELECTION_COLOR));
        painter.circle(rotate, HANDLE_SIZE, egui::Color32::WHITE, stroke);
        painter.rect(
            egui::Rect::from_center_size(scale, egui::vec2(HANDLE_SIZE, HANDLE_SIZE) * 2.0),
            0.0,
            egui::Color32::WHITE,
            stroke,
            egui::StrokeKind::Middle,
        );
    }

    /// The handle at `pointer`, if any.
    pub fn handle_at(&self, pointer: egui::Pos2) -> Option<Handle> {
        let (rotate, scale) = self.handles?;
        if pointer.distance(rotate) <= HANDLE_REACH {
            Some(Handle::Rotate)
        } else if pointer.distance(scale) <= HANDLE_REACH {
            Some(Handle::Scale)
        } else {
            None
        }
    }
}

/// The angle of `pointer` around `center`, in degrees.
pub(super) fn angle_around(center: egui::Pos2, pointer: egui::Pos2) -> f32 {
    let v = pointer - center;
    v.y.atan2(v.x).to_degrees()
}

/// The world rotation a rotation drag gives, `pointer` being where it is:
/// by steps of [`ROTATION_STEP`] when `stepped`.
pub(super) fn dragged_rotation(
    center: egui::Pos2,
    start_rotation: f32,
    start_angle: f32,
    pointer: egui::Pos2,
    stepped: bool,
) -> f32 {
    let rotation = start_rotation + angle_around(center, pointer) - start_angle;
    // Kept between -180 and 180
    let rotation = (rotation + 180.0).rem_euclid(360.0) - 180.0;
    if stepped {
        (rotation / ROTATION_STEP).round() * ROTATION_STEP
    } else {
        rotation
    }
}

/// The scale a scale drag gives, `pointer` being where it is: each axis by
/// how much farther from the middle the pointer is along it, or with
/// `uniform` both by how far along its first direction it went.
pub(super) fn dragged_scale(
    center: egui::Pos2,
    rotation: f32,
    start_scale: (f32, f32),
    start_offset: egui::Vec2,
    pointer: egui::Pos2,
    uniform: bool,
) -> (f32, f32) {
    let offset = turned(pointer - center, -rotation);
    let ratio = if uniform {
        let along = offset.dot(start_offset) / start_offset.length_sq().max(1.0);
        egui::vec2(along, along)
    } else {
        egui::vec2(
            offset.x.abs() / start_offset.x.abs().max(1.0),
            offset.y.abs() / start_offset.y.abs().max(1.0),
        )
    };
    (
        (start_scale.0 * ratio.x).max(MIN_SCALE),
        (start_scale.1 * ratio.y).max(MIN_SCALE),
    )
}

/// Where the pointer is in a sprite's own frame: from its middle, turned
/// back.
pub(super) fn offset_in_sprite(
    center: egui::Pos2,
    rotation: f32,
    pointer: egui::Pos2,
) -> egui::Vec2 {
    turned(pointer - center, -rotation)
}

/// Whether what `rect` (on screen, before turning) shows, turned by
/// `rotation` radians around its middle, covers `point`.
pub(super) fn turned_rect_contains(rect: egui::Rect, rotation: f32, point: egui::Pos2) -> bool {
    let offset = offset_in_sprite(rect.center(), rotation, point);
    offset.x.abs() <= rect.width() / 2.0 && offset.y.abs() <= rect.height() / 2.0
}

/// Whether what `rect` (on screen, before turning) shows, turned by
/// `rotation` radians around its middle, touches `area`: neither lies wholly
/// to one side of the other, along the area's sides or along its own.
pub(super) fn turned_rect_touches(rect: egui::Rect, rotation: f32, area: egui::Rect) -> bool {
    let corners = Gizmo::new(rect, rotation, false).corners;
    if !egui::Rect::from_points(&corners).intersects(area) {
        return false;
    }
    let center = rect.center();
    let area_corners = [
        area.left_top(),
        area.right_top(),
        area.right_bottom(),
        area.left_bottom(),
    ]
    .map(|corner| egui::Pos2::ZERO + offset_in_sprite(center, rotation, corner));
    egui::Rect::from_points(&area_corners)
        .intersects(egui::Rect::from_center_size(egui::Pos2::ZERO, rect.size()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_handles_follow_the_turned_sprite() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(40.0, 20.0));
        let gizmo = Gizmo::new(rect, 0.0, true);
        let (rotate, scale) = gizmo.handles.unwrap();
        assert_eq!(rotate, egui::pos2(120.0, 76.0));
        assert_eq!(scale, egui::pos2(140.0, 120.0));
        assert_eq!(
            gizmo.handle_at(egui::pos2(121.0, 78.0)),
            Some(Handle::Rotate)
        );
        assert_eq!(
            gizmo.handle_at(egui::pos2(138.0, 119.0)),
            Some(Handle::Scale)
        );
        assert_eq!(gizmo.handle_at(rect.center()), None);

        // A quarter turn: the rotation handle is right of it
        let turned = Gizmo::new(rect, std::f32::consts::FRAC_PI_2, true);
        let (rotate, scale) = turned.handles.unwrap();
        assert!(
            (rotate - egui::pos2(154.0, 110.0)).length() < 1e-3,
            "{:?}",
            rotate
        );
        assert!(
            (scale - egui::pos2(110.0, 130.0)).length() < 1e-3,
            "{:?}",
            scale
        );
        assert!(
            Gizmo::new(rect, 0.0, false).handles.is_none(),
            "a tilemap has none"
        );
    }

    #[test]
    fn test_turned_sprites_are_picked_where_they_are_drawn() {
        // 100 x 10, turned an eighth: a bar from top-left to bottom-right
        let rect = egui::Rect::from_center_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 10.0));
        let eighth = std::f32::consts::FRAC_PI_4;
        assert!(turned_rect_contains(rect, eighth, egui::pos2(30.0, 30.0)));
        assert!(!turned_rect_contains(rect, eighth, egui::pos2(45.0, 0.0)));
        assert!(turned_rect_contains(rect, 0.0, egui::pos2(45.0, 0.0)));

        // A box over the end of the unturned bar misses the turned one; one
        // over the turned bar's end touches it
        let off = egui::Rect::from_min_max(egui::pos2(40.0, -4.0), egui::pos2(50.0, 4.0));
        assert!(turned_rect_touches(rect, 0.0, off));
        assert!(!turned_rect_touches(rect, eighth, off));
        let end = egui::Rect::from_min_max(egui::pos2(30.0, 30.0), egui::pos2(60.0, 60.0));
        assert!(turned_rect_touches(rect, eighth, end));
        // Within the turned bar's bounds, beside the bar itself
        let beside = egui::Rect::from_min_max(egui::pos2(15.0, -35.0), egui::pos2(35.0, -15.0));
        assert!(
            egui::Rect::from_points(&Gizmo::new(rect, eighth, false).corners).intersects(beside)
        );
        assert!(!turned_rect_touches(rect, eighth, beside));
    }

    #[test]
    fn test_drags_turn_and_scale() {
        let center = egui::pos2(0.0, 0.0);
        // From right of the middle to below it: a quarter turn clockwise
        let start = angle_around(center, egui::pos2(10.0, 0.0));
        let rotation = dragged_rotation(center, 10.0, start, egui::pos2(0.0, 10.0), false);
        assert!((rotation - 100.0).abs() < 1e-3);
        let stepped = dragged_rotation(center, 10.0, start, egui::pos2(0.0, 10.0), true);
        assert_eq!(stepped, 105.0);
        let wrapped = dragged_rotation(center, 170.0, start, egui::pos2(0.0, 10.0), false);
        assert!((wrapped - -100.0).abs() < 1e-3, "{}", wrapped);

        // Twice as far from the middle: twice the scale; along one axis only
        let from = egui::vec2(20.0, 10.0);
        let scale = dragged_scale(center, 0.0, (1.0, 2.0), from, egui::pos2(40.0, 10.0), false);
        assert_eq!(scale, (2.0, 2.0));
        let uniform = dragged_scale(center, 0.0, (1.0, 2.0), from, egui::pos2(40.0, 20.0), true);
        assert_eq!(uniform, (2.0, 4.0));
        let crossed = dragged_scale(
            center,
            0.0,
            (1.0, 1.0),
            from,
            egui::pos2(-40.0, -20.0),
            true,
        );
        assert_eq!(crossed, (MIN_SCALE, MIN_SCALE), "never flipped or zero");
    }
}

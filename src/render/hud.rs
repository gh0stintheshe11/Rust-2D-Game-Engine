//! What scripts draw for a frame: text, rectangles (panels, bars), lines,
//! circles, images (icons) and buttons, over the game, laid out in the
//! camera frame's pixels (see [`CameraFrame::size`](super::CameraFrame::size))
//! so they scale with the game, or in the world (labels over enemies),
//! where they move and zoom with it.

use super::text::{HudText, paint_text};
use std::path::{Path, PathBuf};

/// One thing drawn over the game, in the order scripts drew them: later
/// ones cover earlier ones.
#[derive(Clone, Debug, PartialEq)]
pub enum HudItem {
    Text(HudText),
    Rect(HudRect),
    Line(HudLine),
    Circle(HudCircle),
    Image(HudImage),
    Button(HudButton),
}

/// A filled rectangle, optionally rounded and outlined.
#[derive(Clone, Debug, PartialEq)]
pub struct HudRect {
    /// Top-left corner; (0, 0) is the camera frame's top-left corner.
    pub position: (f32, f32),
    pub size: (f32, f32),
    pub color: egui::Color32,
    /// Corner radius.
    pub radius: f32,
    /// Outline color and width (0 for none), drawn inside the rectangle.
    pub outline: (egui::Color32, f32),
}

/// A straight line.
#[derive(Clone, Debug, PartialEq)]
pub struct HudLine {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub color: egui::Color32,
    pub width: f32,
}

/// A filled circle, optionally outlined.
#[derive(Clone, Debug, PartialEq)]
pub struct HudCircle {
    pub center: (f32, f32),
    pub radius: f32,
    pub color: egui::Color32,
    /// Outline color and width (0 for none), drawn on the circle's edge.
    pub outline: (egui::Color32, f32),
}

/// An image file, drawn whole.
#[derive(Clone, Debug, PartialEq)]
pub struct HudImage {
    pub path: PathBuf,
    /// Top-left corner.
    pub position: (f32, f32),
    /// Width and height; a missing one follows from the other and the
    /// image's proportions, and both missing make the image's own size
    /// (one image pixel per camera frame pixel).
    pub size: (Option<f32>, Option<f32>),
    /// Color the image is multiplied by (premultiplied); white shows it as
    /// is.
    pub tint: egui::Color32,
}

/// A button as drawn this frame: a rectangle with a label centered in it,
/// colored for its state (normal, hovered, pressed) by whoever made it.
#[derive(Clone, Debug, PartialEq)]
pub struct HudButton {
    pub label: String,
    /// Top-left corner.
    pub position: (f32, f32),
    pub size: (f32, f32),
    /// Font height of the label.
    pub text_size: f32,
    pub text_color: egui::Color32,
    pub background: egui::Color32,
    pub radius: f32,
    /// Outline color and width (0 for none).
    pub outline: (egui::Color32, f32),
    /// A font file of the game for the label; the default font when `None`.
    pub font: Option<PathBuf>,
}

impl HudButton {
    /// Whether a point (in camera frame pixels) is on the button.
    pub fn contains(&self, point: (f32, f32)) -> bool {
        let (x, y) = self.position;
        let (width, height) = self.size;
        point.0 >= x && point.0 <= x + width && point.1 >= y && point.1 <= y + height
    }
}

/// Paint what scripts drew; `origin` is the screen position of the camera
/// frame's top-left corner and `scale` the screen pixels per camera frame
/// pixel (for what's drawn in the world: the screen position of the
/// world's origin and the zoom). `image` gives the GPU texture of an image
/// file and its size in pixels (`None` skips the image), `font` the font
/// family of a font file (see [`GameFonts::family`](super::GameFonts::family)).
pub fn paint_hud(
    painter: &egui::Painter,
    items: &[HudItem],
    origin: egui::Pos2,
    scale: f32,
    mut image: impl FnMut(&Path) -> Option<(egui::TextureId, (u32, u32))>,
    mut font: impl FnMut(&Path) -> egui::FontFamily,
) {
    let rect = |position: (f32, f32), size: (f32, f32)| {
        egui::Rect::from_min_size(
            origin + egui::vec2(position.0 * scale, position.1 * scale),
            egui::vec2(size.0 * scale, size.1 * scale),
        )
    };
    let point = |position: (f32, f32)| origin + egui::vec2(position.0 * scale, position.1 * scale);
    for item in items {
        match item {
            HudItem::Text(text) => paint_text(painter, text, origin, scale, &mut font),
            HudItem::Line(line) => {
                painter.line_segment(
                    [point(line.from), point(line.to)],
                    egui::Stroke::new(line.width * scale, line.color),
                );
            }
            HudItem::Circle(circle) => {
                painter.circle(
                    point(circle.center),
                    circle.radius * scale,
                    circle.color,
                    egui::Stroke::new(circle.outline.1 * scale, circle.outline.0),
                );
            }
            HudItem::Rect(shape) => {
                painter.rect(
                    rect(shape.position, shape.size),
                    shape.radius * scale,
                    shape.color,
                    egui::Stroke::new(shape.outline.1 * scale, shape.outline.0),
                    egui::StrokeKind::Inside,
                );
            }
            HudItem::Image(picture) => {
                let Some((texture, (width, height))) = image(&picture.path) else {
                    continue;
                };
                let (width, height) = (width.max(1) as f32, height.max(1) as f32);
                let size = match picture.size {
                    (Some(w), Some(h)) => (w, h),
                    (Some(w), None) => (w, w * height / width),
                    (None, Some(h)) => (h * width / height, h),
                    (None, None) => (width, height),
                };
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                painter.image(texture, rect(picture.position, size), uv, picture.tint);
            }
            HudItem::Button(button) => {
                let area = rect(button.position, button.size);
                painter.rect(
                    area,
                    button.radius * scale,
                    button.background,
                    egui::Stroke::new(button.outline.1 * scale, button.outline.0),
                    egui::StrokeKind::Inside,
                );
                let size = button.text_size * scale;
                if size >= 1.0 {
                    let family = button
                        .font
                        .as_deref()
                        .map_or(egui::FontFamily::Proportional, &mut font);
                    painter.text(
                        area.center(),
                        egui::Align2::CENTER_CENTER,
                        &button.label,
                        egui::FontId::new(size, family),
                        button.text_color,
                    );
                }
            }
        }
    }
}

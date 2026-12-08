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
    TextField(HudTextField),
    /// A widget's text, placed in its rectangle
    Label(HudLabel),
    /// What's drawn after it is cut to this rectangle; `None` ends that
    Clip(Option<HudClip>),
}

/// Text a widget places in a rectangle: aligned to its left (with
/// `padding` room), centered or aligned to its right, centered
/// vertically, and cut at the rectangle's edges.
#[derive(Clone, Debug, PartialEq)]
pub struct HudLabel {
    pub text: String,
    /// The rectangle's top-left corner, and its size.
    pub position: (f32, f32),
    pub size: (f32, f32),
    /// Font height.
    pub text_size: f32,
    pub color: egui::Color32,
    pub align: super::TextAlign,
    /// Room between the text and the edge it's aligned to.
    pub padding: f32,
    /// A font file of the game; the default font when `None`.
    pub font: Option<PathBuf>,
}

/// A rectangle drawings are cut to (see [`HudItem::Clip`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudClip {
    pub position: (f32, f32),
    pub size: (f32, f32),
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

/// Room between a text field's edge and its text, in camera frame pixels.
pub const TEXT_FIELD_PADDING: f32 = 8.0;

/// A text field scripts draw (`text_field`): its box, its text or, while
/// that's empty, its placeholder, and with the focus a caret after the
/// text. Text wider than the box shows its end.
#[derive(Clone, Debug, PartialEq)]
pub struct HudTextField {
    /// Top-left corner.
    pub position: (f32, f32),
    pub size: (f32, f32),
    pub text: String,
    /// Shown while the text is empty, in `placeholder_color`
    pub placeholder: String,
    /// Font height of the text.
    pub text_size: f32,
    pub text_color: egui::Color32,
    pub placeholder_color: egui::Color32,
    pub background: egui::Color32,
    pub radius: f32,
    /// Outline color and width (0 for none).
    pub outline: (egui::Color32, f32),
    /// It has the keyboard: a caret shows after the text, and the
    /// system's input method (for Chinese, Japanese, ...) is on
    pub focused: bool,
    /// A font file of the game for the text; the default font when `None`.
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
    // What's drawn is cut to the latest clip rectangle, within the painter's
    let base = painter.clone();
    let mut clipped = base.clone();
    let painter = &mut clipped;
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
            HudItem::Clip(clip) => {
                *painter = match clip {
                    Some(clip) => {
                        let area = rect(clip.position, clip.size).intersect(base.clip_rect());
                        base.with_clip_rect(area)
                    }
                    None => base.clone(),
                };
            }
            HudItem::Label(label) => {
                let size = label.text_size * scale;
                if size < 1.0 {
                    continue;
                }
                let area = rect(label.position, label.size);
                let family = label
                    .font
                    .as_deref()
                    .map_or(egui::FontFamily::Proportional, &mut font);
                let padding = label.padding * scale;
                let (anchor, align) = match label.align {
                    super::TextAlign::Left => (
                        egui::pos2(area.left() + padding, area.center().y),
                        egui::Align2::LEFT_CENTER,
                    ),
                    super::TextAlign::Center => (area.center(), egui::Align2::CENTER_CENTER),
                    super::TextAlign::Right => (
                        egui::pos2(area.right() - padding, area.center().y),
                        egui::Align2::RIGHT_CENTER,
                    ),
                };
                painter
                    .with_clip_rect(area.intersect(painter.clip_rect()))
                    .text(
                        anchor,
                        align,
                        &label.text,
                        egui::FontId::new(size, family),
                        label.color,
                    );
            }
            HudItem::TextField(field) => {
                let area = rect(field.position, field.size);
                painter.rect(
                    area,
                    field.radius * scale,
                    field.background,
                    egui::Stroke::new(field.outline.1 * scale, field.outline.0),
                    egui::StrokeKind::Inside,
                );
                let size = field.text_size * scale;
                if size < 1.0 {
                    continue;
                }
                let family = field
                    .font
                    .as_deref()
                    .map_or(egui::FontFamily::Proportional, &mut font);
                let font = egui::FontId::new(size, family);
                let inside = area.shrink2(egui::vec2(TEXT_FIELD_PADDING * scale, 0.0));
                let (shown, color) = if field.text.is_empty() {
                    (&field.placeholder, field.placeholder_color)
                } else {
                    (&field.text, field.text_color)
                };
                let galley = painter.layout_no_wrap(shown.clone(), font.clone(), color);
                // The text's end (where the caret is) stays in view
                let width = if field.text.is_empty() {
                    0.0
                } else {
                    galley.size().x
                };
                let left = if field.focused && width > inside.width() {
                    inside.right() - width
                } else {
                    inside.left()
                };
                let top = area.center().y - galley.size().y / 2.0;
                painter
                    .with_clip_rect(inside.intersect(painter.clip_rect()))
                    .galley(egui::pos2(left, top), galley, color);
                if field.focused {
                    let caret = left + width + scale;
                    let half = size * 0.6;
                    painter.line_segment(
                        [
                            egui::pos2(caret, area.center().y - half),
                            egui::pos2(caret, area.center().y + half),
                        ],
                        egui::Stroke::new(2.0 * scale, field.text_color),
                    );
                    // The system's input method writes here
                    let cursor = egui::Rect::from_min_size(
                        egui::pos2(caret, area.center().y - half),
                        egui::vec2(1.0, 2.0 * half),
                    );
                    let layer = painter.layer_id();
                    let to_global = painter
                        .ctx()
                        .layer_transform_to_global(layer)
                        .unwrap_or_default();
                    painter.ctx().output_mut(|output| {
                        output.ime = Some(egui::output::IMEOutput {
                            purpose: egui::IMEPurpose::Normal,
                            rect: to_global * area,
                            cursor_rect: to_global * cursor,
                            should_interrupt_composition: false,
                        });
                    });
                }
            }
        }
    }
}

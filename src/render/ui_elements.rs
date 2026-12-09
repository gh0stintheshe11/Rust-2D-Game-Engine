//! UI elements: entities drawn as the game's UI, laid out in the camera
//! frame (the coordinates scripts' `draw_rect` and widgets use) instead of
//! the world, so they stay where they are on screen as the camera moves.
//!
//! An entity is one when its `ui` attribute names its kind: `panel` (a
//! rectangle), `label` (text), `button` (text on a rectangle, which the
//! game makes clickable: see `LuaScripting`), `image` (its first image) or
//! `bar` (a rectangle filled `value` of the way: health, loading). Its `x`
//! and `y` are its top-left corner in the camera frame's pixels, or, under
//! another UI element, from that element's corner; its `ui_size` (Vector2)
//! is its size. What it looks like is in its attributes (`text`,
//! `text_size`, `text_color`, `align`, `color`, `accent`, `outline`,
//! `outline_width`, `radius`, `value`), the engine's look where it has
//! none. Hidden and inactive elements (and those under hidden or inactive
//! entities) aren't drawn.

use std::path::PathBuf;

use egui::Color32;
use uuid::Uuid;

use super::{HudButton, HudImage, HudItem, HudLabel, HudRect, TextAlign, parse_color};
use crate::scene::{Entity, Scene};

/// The attribute naming the kind of UI element an entity is.
pub const UI_ATTRIBUTE: &str = "ui";
/// An element's size.
pub const UI_SIZE: &str = "ui_size";

/// The kinds of UI elements, and their names.
pub const UI_KINDS: [(UiKind, &str); 5] = [
    (UiKind::Panel, "panel"),
    (UiKind::Label, "label"),
    (UiKind::Button, "button"),
    (UiKind::Image, "image"),
    (UiKind::Bar, "bar"),
];

/// A kind of UI element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiKind {
    Panel,
    Label,
    Button,
    Image,
    Bar,
}

impl UiKind {
    pub fn parse(name: &str) -> Option<Self> {
        UI_KINDS
            .iter()
            .find(|(_, kind)| *kind == name.trim())
            .map(|(kind, _)| *kind)
    }

    pub fn name(self) -> &'static str {
        UI_KINDS
            .iter()
            .find(|(kind, _)| *kind == self)
            .map_or("", |(_, name)| name)
    }
}

/// The engine's look: what elements are without attributes saying
/// otherwise (as scripts' widgets look before `ui_style`).
pub const UI_TEXT_SIZE: f32 = 22.0;
const UI_BACKGROUND: Color32 = Color32::from_rgba_unmultiplied_const(46, 52, 70, 230);
const UI_ACCENT: Color32 = Color32::from_rgb(90, 160, 255);
const UI_OUTLINE: (Color32, f32) = (
    Color32::from_rgba_unmultiplied_const(255, 255, 255, 64),
    1.5,
);
const UI_RADIUS: f32 = 8.0;
/// An element's size without a `ui_size`.
pub const UI_DEFAULT_SIZE: (f32, f32) = (160.0, 44.0);

/// A UI element, where it is in the camera frame and what it looks like.
#[derive(Clone, Debug, PartialEq)]
pub struct UiElement {
    pub entity: Uuid,
    pub kind: UiKind,
    /// Top-left corner, in the camera frame's pixels
    pub position: (f32, f32),
    pub size: (f32, f32),
    pub text: String,
    pub text_size: f32,
    pub text_color: Color32,
    pub align: TextAlign,
    /// A panel's, a button's or a bar's background; a label's, if any
    pub background: Color32,
    /// A bar's filled part
    pub accent: Color32,
    pub outline: (Color32, f32),
    pub radius: f32,
    /// How full a bar is, 0 to 1
    pub value: f32,
    /// An image element's image
    pub image: Option<PathBuf>,
    /// The keyboard and gamepad can focus a button (`focusable`, true by
    /// default), and it has the focus first (`default`)
    pub focusable: bool,
    pub default_focus: bool,
}

/// An element's color attribute, if it's one; why not, if it isn't.
fn color(entity: &Entity, name: &str, problems: &mut Vec<String>) -> Option<Color32> {
    let text = entity.get_string(name)?;
    if text.trim().is_empty() {
        return None;
    }
    parse_color(text)
        .map_err(|problem| {
            problems.push(format!(
                "UI element '{}': {}: {}",
                entity.name, name, problem
            ))
        })
        .ok()
}

/// Where an entity's UI element is in the camera frame: its `x`/`y` plus
/// those of the UI elements it's under.
fn frame_position(scene: &Scene, entity: &Entity) -> (f32, f32) {
    let (mut x, mut y) = (entity.get_x(), entity.get_y());
    let mut parent = entity.parent;
    let mut steps = 0;
    while let Some(id) = parent {
        let Ok(above) = scene.get_entity(id) else {
            break;
        };
        if above
            .get_string(UI_ATTRIBUTE)
            .and_then(UiKind::parse)
            .is_none()
            || steps > 64
        {
            break;
        }
        x += above.get_x();
        y += above.get_y();
        parent = above.parent;
        steps += 1;
    }
    (x, y)
}

/// Whether an entity is a UI element (its `ui` names a kind).
pub fn is_ui_element(entity: &Entity) -> bool {
    entity
        .get_string(UI_ATTRIBUTE)
        .and_then(UiKind::parse)
        .is_some()
}

/// A scene's UI elements, in the order they're drawn (by `z`, an element
/// over those it's under, then in the scene's order), and what's wrong
/// with their attributes, worded for the console. With `hidden`, hidden
/// and inactive ones too (the editor shows them).
pub fn ui_elements(scene: &Scene, hidden: bool) -> (Vec<UiElement>, Vec<String>) {
    let mut problems = Vec::new();
    let mut elements: Vec<(f32, usize, usize, UiElement)> = Vec::new();
    for (order, entity) in scene.entities.values().enumerate() {
        let Some(kind_name) = entity.get_string(UI_ATTRIBUTE) else {
            continue;
        };
        if kind_name.trim().is_empty() {
            continue;
        }
        let Some(kind) = UiKind::parse(kind_name) else {
            problems.push(format!(
                "UI element '{}': unknown kind {:?} (panel, label, button, image or bar)",
                entity.name, kind_name
            ));
            continue;
        };
        if !hidden && !(scene.is_visible(entity) && scene.is_active(entity)) {
            continue;
        }
        let size = entity
            .get_vector2(UI_SIZE)
            .filter(|(w, h)| w.is_finite() && h.is_finite())
            .map_or(UI_DEFAULT_SIZE, |(w, h)| (w.max(0.0), h.max(0.0)));
        let align = match entity.get_string("align").map(str::trim) {
            Some("left") => TextAlign::Left,
            Some("right") => TextAlign::Right,
            Some("center") => TextAlign::Center,
            // Buttons' and bars' text centered, labels' on the left
            _ if kind == UiKind::Label => TextAlign::Left,
            _ => TextAlign::Center,
        };
        let opacity = entity
            .get_float("opacity")
            .filter(|opacity| opacity.is_finite())
            .map_or(1.0, |opacity| opacity.clamp(0.0, 1.0));
        let faded = |color: Color32| color.gamma_multiply(opacity);
        let background = color(entity, "color", &mut problems).unwrap_or(match kind {
            UiKind::Label | UiKind::Image => Color32::TRANSPARENT,
            _ => UI_BACKGROUND,
        });
        let outline = match kind {
            UiKind::Label | UiKind::Image => (Color32::TRANSPARENT, 0.0),
            _ => UI_OUTLINE,
        };
        let outline = (
            color(entity, "outline", &mut problems).unwrap_or(outline.0),
            entity
                .get_float("outline_width")
                .filter(|width| width.is_finite())
                .map_or(outline.1, |width| width.max(0.0)),
        );
        let element = UiElement {
            entity: entity.id,
            kind,
            position: frame_position(scene, entity),
            size,
            text: entity.get_string("text").unwrap_or_default().to_string(),
            text_size: entity
                .get_float("text_size")
                .filter(|size| size.is_finite() && *size > 0.0)
                .unwrap_or(UI_TEXT_SIZE),
            text_color: faded(color(entity, "text_color", &mut problems).unwrap_or(Color32::WHITE)),
            align,
            background: faded(background),
            accent: faded(color(entity, "accent", &mut problems).unwrap_or(UI_ACCENT)),
            outline: (faded(outline.0), outline.1),
            radius: entity
                .get_float("radius")
                .filter(|radius| radius.is_finite())
                .map_or(UI_RADIUS, |radius| radius.max(0.0)),
            value: entity
                .get_float("value")
                .filter(|value| value.is_finite())
                .map_or(1.0, |value| value.clamp(0.0, 1.0)),
            image: entity.images.first().cloned(),
            focusable: entity.get_bool("focusable").unwrap_or(true),
            default_focus: entity.get_bool("default").unwrap_or(false),
        };
        let z = entity
            .get_float("z")
            .filter(|z| z.is_finite())
            .unwrap_or(0.0);
        elements.push((z, scene.depth(entity), order, element));
    }
    elements.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    (
        elements
            .into_iter()
            .map(|(_, _, _, element)| element)
            .collect(),
        problems,
    )
}

impl UiElement {
    /// Its rectangle in the camera frame: top-left corner, size.
    pub fn area(&self) -> ((f32, f32), (f32, f32)) {
        (self.position, self.size)
    }

    /// Whether a point of the camera frame is on it.
    pub fn contains(&self, point: (f32, f32)) -> bool {
        let ((x, y), (w, h)) = self.area();
        point.0 >= x && point.0 <= x + w && point.1 >= y && point.1 <= y + h
    }

    /// A button as drawn with this background and outline (hovered,
    /// pressed, focused: the game works those out).
    pub fn button(&self, background: Color32, outline: (Color32, f32)) -> HudItem {
        HudItem::Button(HudButton {
            label: self.text.clone(),
            position: self.position,
            size: self.size,
            text_size: self.text_size,
            text_color: self.text_color,
            background,
            radius: self.radius,
            outline,
            font: None,
        })
    }

    /// What draws it, as it is when nothing's done to it.
    pub fn items(&self) -> Vec<HudItem> {
        let rect = |position: (f32, f32), size: (f32, f32), color: Color32, outline| {
            HudItem::Rect(HudRect {
                position,
                size,
                color,
                radius: self.radius,
                outline,
            })
        };
        let text = |align: TextAlign| {
            HudItem::Label(HudLabel {
                text: self.text.clone(),
                position: self.position,
                size: self.size,
                text_size: self.text_size,
                color: self.text_color,
                align,
                padding: if align == TextAlign::Center { 0.0 } else { 8.0 },
                font: None,
            })
        };
        let mut items = Vec::new();
        match self.kind {
            UiKind::Panel => items.push(rect(
                self.position,
                self.size,
                self.background,
                self.outline,
            )),
            UiKind::Label => {
                if self.background != Color32::TRANSPARENT || self.outline.1 > 0.0 {
                    items.push(rect(
                        self.position,
                        self.size,
                        self.background,
                        self.outline,
                    ));
                }
                items.push(text(self.align));
            }
            UiKind::Button => items.push(self.button(self.background, self.outline)),
            UiKind::Image => {
                if let Some(path) = &self.image {
                    items.push(HudItem::Image(HudImage {
                        path: path.clone(),
                        position: self.position,
                        size: (Some(self.size.0), Some(self.size.1)),
                        tint: self.text_color,
                    }));
                }
            }
            UiKind::Bar => {
                items.push(rect(
                    self.position,
                    self.size,
                    self.background,
                    (Color32::TRANSPARENT, 0.0),
                ));
                let filled = (self.size.0 * self.value, self.size.1);
                if filled.0 > 0.0 {
                    items.push(rect(
                        self.position,
                        filled,
                        self.accent,
                        (Color32::TRANSPARENT, 0.0),
                    ));
                }
                items.push(rect(
                    self.position,
                    self.size,
                    Color32::TRANSPARENT,
                    self.outline,
                ));
                if !self.text.is_empty() {
                    items.push(text(self.align));
                }
            }
        }
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::AttributeValue;

    #[test]
    fn test_ui_elements_are_laid_out_in_the_camera_frame() {
        let mut scene = Scene::new("menu").unwrap();
        let set = |scene: &mut Scene, id: Uuid, values: Vec<(&str, AttributeValue)>| {
            let entity = scene.get_entity_mut(id).unwrap();
            for (name, value) in values {
                entity.set_or_create_attribute(name, value).unwrap();
            }
        };
        let text = |text: &str| AttributeValue::String(text.to_string());
        // A panel, a button under it, a bar half full, a sprite (not UI)
        let panel = scene.create_entity("panel").unwrap();
        set(
            &mut scene,
            panel,
            vec![
                ("ui", text("panel")),
                ("x", AttributeValue::Float(100.0)),
                ("y", AttributeValue::Float(50.0)),
                ("ui_size", AttributeValue::Vector2(300.0, 200.0)),
                ("color", text("#10182c")),
            ],
        );
        let play = scene.create_entity("play").unwrap();
        scene.get_entity_mut(play).unwrap().parent = Some(panel);
        set(
            &mut scene,
            play,
            vec![
                ("ui", text("button")),
                ("x", AttributeValue::Float(20.0)),
                ("y", AttributeValue::Float(30.0)),
                ("text", text("Play")),
                ("z", AttributeValue::Float(1.0)),
            ],
        );
        let health = scene.create_entity("health").unwrap();
        set(
            &mut scene,
            health,
            vec![
                ("ui", text("bar")),
                ("value", AttributeValue::Float(0.5)),
                ("ui_size", AttributeValue::Vector2(100.0, 10.0)),
                ("accent", text("#ff0000")),
            ],
        );
        scene.create_entity("sprite").unwrap();

        let (elements, problems) = ui_elements(&scene, false);
        assert!(problems.is_empty(), "{:?}", problems);
        let kinds: Vec<UiKind> = elements.iter().map(|element| element.kind).collect();
        assert_eq!(kinds, [UiKind::Panel, UiKind::Bar, UiKind::Button], "by z");
        let button = &elements[2];
        assert_eq!(button.position, (120.0, 80.0), "from its panel's corner");
        assert_eq!(button.size, UI_DEFAULT_SIZE);
        assert_eq!(button.align, TextAlign::Center);
        assert!(button.contains((130.0, 90.0)) && !button.contains((10.0, 10.0)));
        assert_eq!(elements[0].background, Color32::from_rgb(16, 24, 44));
        // The bar: its track, its red half, its outline
        match &elements[1].items()[..] {
            [HudItem::Rect(_), HudItem::Rect(fill), HudItem::Rect(_)] => {
                assert_eq!(fill.size, (50.0, 10.0));
                assert_eq!(fill.color, Color32::RED);
            }
            other => panic!("a bar: {:?}", other),
        }

        // Hidden ones aren't drawn (but listed for the editor); mistakes
        // are reported
        scene.get_entity_mut(panel).unwrap().visible = false;
        set(&mut scene, health, vec![("accent", text("red"))]);
        let wrong = scene.create_entity("wrong").unwrap();
        set(&mut scene, wrong, vec![("ui", text("slidr"))]);
        let (elements, problems) = ui_elements(&scene, false);
        assert_eq!(elements.len(), 1, "the panel and its button are hidden");
        assert_eq!(problems.len(), 2, "{:?}", problems);
        assert!(problems.iter().any(|problem| problem.contains("slidr")));
        assert_eq!(ui_elements(&scene, true).0.len(), 3);
    }
}

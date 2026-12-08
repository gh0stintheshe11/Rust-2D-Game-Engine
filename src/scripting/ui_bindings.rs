//! Bindings drawing for the current frame: rectangles, lines, circles and
//! images, over the game in the camera frame's pixels like `draw_text`, or
//! in the world with `world = true`. The widgets (`button`, `slider`, ...)
//! are in `widgets`; they share the option readers here.

use std::cell::RefCell;
use std::rc::Rc;

use egui::Color32;
use mlua::{Table, Value};

use super::LuaScripting;
use crate::project::ProjectManager;
use crate::render::{HudCircle, HudImage, HudItem, HudLine, HudRect, parse_color};

/// Width of an outline given only a color.
const DEFAULT_OUTLINE_WIDTH: f32 = 2.0;

pub(super) fn ui_error(function: &str, message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::external(format!("{}: {}", function, message))
}

/// A position and size, which must be finite (and the size at least 0).
pub(super) fn area(
    function: &str,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> mlua::Result<((f32, f32), (f32, f32))> {
    if ![x, y, width, height].iter().all(|v| v.is_finite()) {
        return Err(ui_error(
            function,
            "the position and size must be finite numbers",
        ));
    }
    if width < 0.0 || height < 0.0 {
        return Err(ui_error(
            function,
            "the width and height must be at least 0",
        ));
    }
    Ok(((x, y), (width, height)))
}

/// Go through an options table: `apply` takes each option, and returns
/// whether its value has the right type. Unknown options are errors.
pub(super) fn read_options(
    function: &str,
    options: Option<&Table>,
    known: &[&str],
    mut apply: impl FnMut(&str, Value) -> mlua::Result<bool>,
) -> mlua::Result<()> {
    let Some(options) = options else {
        return Ok(());
    };
    for pair in options.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = key else {
            return Err(ui_error(
                function,
                format!("option names must be strings, got a {}", key.type_name()),
            ));
        };
        let key = key.to_str()?.to_string();
        if !known.contains(&key.as_str()) {
            return Err(ui_error(
                function,
                format!("unknown option '{}' (expected {})", key, known.join(", ")),
            ));
        }
        let type_name = value.type_name();
        if !apply(&key, value)? {
            return Err(ui_error(
                function,
                format!("{} has the wrong type ({})", key, type_name),
            ));
        }
    }
    Ok(())
}

/// A boolean option: `None` when it isn't a boolean.
pub(super) fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Boolean(value) => Some(*value),
        _ => None,
    }
}

/// A string option: `None` when it isn't a string.
pub(super) fn string(value: &Value) -> mlua::Result<Option<String>> {
    match value {
        Value::String(text) => Ok(Some(text.to_str()?.to_string())),
        _ => Ok(None),
    }
}

/// A color option: `None` when it isn't a string.
pub(super) fn color(function: &str, value: &Value) -> mlua::Result<Option<Color32>> {
    match value {
        Value::String(text) => parse_color(&text.to_str()?)
            .map(Some)
            .map_err(|e| ui_error(function, e)),
        _ => Ok(None),
    }
}

/// A number option that must be at least 0 (above 0 with `positive`):
/// `None` when it isn't a number.
pub(super) fn number(
    function: &str,
    key: &str,
    value: &Value,
    positive: bool,
) -> mlua::Result<Option<f32>> {
    let number = match value {
        Value::Number(number) => *number as f32,
        Value::Integer(number) => *number as f32,
        _ => return Ok(None),
    };
    let valid = number.is_finite()
        && if positive {
            number > 0.0
        } else {
            number >= 0.0
        };
    if valid {
        Ok(Some(number))
    } else {
        let expected = if positive { "above 0" } else { "at least 0" };
        Err(ui_error(function, format!("{} must be {}", key, expected)))
    }
}

/// Where drawing bindings put what they draw: over the game, or in the
/// world.
struct Drawings {
    frame: Rc<RefCell<Vec<HudItem>>>,
    world: Rc<RefCell<Vec<HudItem>>>,
}

impl Drawings {
    fn push(&self, world: bool, item: HudItem) {
        let list = if world { &self.world } else { &self.frame };
        list.borrow_mut().push(item);
    }
}

impl LuaScripting {
    /// The lists drawing bindings fill (see [`Drawings`]).
    fn drawings(&self) -> Drawings {
        Drawings {
            frame: Rc::clone(&self.hud),
            world: Rc::clone(&self.world_hud),
        }
    }

    pub(crate) fn register_ui_bindings(&mut self) -> Result<(), mlua::Error> {
        let globals = self.lua.globals();

        // draw_rect(x, y, width, height [, {color = "#ffffff", radius = 0,
        // outline = color, outline_width = 2, world = false}]): a filled
        // rectangle for the current frame (panels, health bars)
        let drawings = self.drawings();
        let draw_rect = self.lua.create_function(
            move |_, (x, y, width, height, options): (f32, f32, f32, f32, Option<Table>)| {
                const NAME: &str = "draw_rect";
                let (position, size) = area(NAME, x, y, width, height)?;
                let mut rect = HudRect {
                    position,
                    size,
                    color: Color32::WHITE,
                    radius: 0.0,
                    outline: (Color32::TRANSPARENT, 0.0),
                };
                let mut outline_width = None;
                let mut world = false;
                read_options(
                    NAME,
                    options.as_ref(),
                    &["color", "radius", "outline", "outline_width", "world"],
                    |key, value| {
                        Ok(match key {
                            "color" => color(NAME, &value)?.map(|c| rect.color = c).is_some(),
                            "radius" => number(NAME, key, &value, false)?
                                .map(|r| rect.radius = r)
                                .is_some(),
                            "outline" => color(NAME, &value)?.map(|c| rect.outline.0 = c).is_some(),
                            "world" => boolean(&value).map(|w| world = w).is_some(),
                            _ => number(NAME, key, &value, false)?
                                .map(|w| outline_width = Some(w))
                                .is_some(),
                        })
                    },
                )?;
                if rect.outline.0 != Color32::TRANSPARENT {
                    rect.outline.1 = outline_width.unwrap_or(DEFAULT_OUTLINE_WIDTH);
                }
                drawings.push(world, HudItem::Rect(rect));
                Ok(())
            },
        )?;
        globals.set("draw_rect", draw_rect)?;

        // draw_image(path, x, y [, {width, height, color = "#ffffff",
        // opacity = 1, world = false}]): an image file for the current frame
        // (icons, lives). Without width and height it has its own size; with
        // one of them, its proportions.
        let drawings = self.drawings();
        let draw_image = self.lua.create_function(
            move |_, (path, x, y, options): (String, f32, f32, Option<Table>)| {
                const NAME: &str = "draw_image";
                let (position, _) = area(NAME, x, y, 0.0, 0.0)?;
                let (mut width, mut height) = (None, None);
                let (mut tint, mut opacity) = (Color32::WHITE, 1.0);
                let mut world = false;
                read_options(
                    NAME,
                    options.as_ref(),
                    &["width", "height", "color", "opacity", "world"],
                    |key, value| {
                        Ok(match key {
                            "width" => number(NAME, key, &value, true)?
                                .map(|w| width = Some(w))
                                .is_some(),
                            "height" => number(NAME, key, &value, true)?
                                .map(|h| height = Some(h))
                                .is_some(),
                            "color" => color(NAME, &value)?.map(|c| tint = c).is_some(),
                            "world" => boolean(&value).map(|w| world = w).is_some(),
                            _ => number(NAME, key, &value, false)?
                                .map(|o| opacity = o.min(1.0))
                                .is_some(),
                        })
                    },
                )?;
                let image = HudImage {
                    path: ProjectManager::resolve_asset_path(&path),
                    position,
                    size: (width, height),
                    tint: tint.gamma_multiply(opacity),
                };
                drawings.push(world, HudItem::Image(image));
                Ok(())
            },
        )?;
        globals.set("draw_image", draw_image)?;

        // draw_line(x1, y1, x2, y2 [, {color = "#ffffff", width = 2, world =
        // false}]): a line for the current frame (aim lines, paths)
        let drawings = self.drawings();
        let draw_line = self.lua.create_function(
            move |_, (x1, y1, x2, y2, options): (f32, f32, f32, f32, Option<Table>)| {
                const NAME: &str = "draw_line";
                if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
                    return Err(ui_error(NAME, "the ends must be finite numbers"));
                }
                let mut line = HudLine {
                    from: (x1, y1),
                    to: (x2, y2),
                    color: Color32::WHITE,
                    width: DEFAULT_OUTLINE_WIDTH,
                };
                let mut world = false;
                read_options(
                    NAME,
                    options.as_ref(),
                    &["color", "width", "world"],
                    |key, value| {
                        Ok(match key {
                            "color" => color(NAME, &value)?.map(|c| line.color = c).is_some(),
                            "world" => boolean(&value).map(|w| world = w).is_some(),
                            _ => number(NAME, key, &value, true)?
                                .map(|w| line.width = w)
                                .is_some(),
                        })
                    },
                )?;
                drawings.push(world, HudItem::Line(line));
                Ok(())
            },
        )?;
        globals.set("draw_line", draw_line)?;

        // draw_circle(x, y, radius [, {color = "#ffffff", outline = color,
        // outline_width = 2, world = false}]): a filled circle centered on
        // (x, y) for the current frame (a transparent color leaves the
        // outline: a range, a target)
        let drawings = self.drawings();
        let draw_circle = self.lua.create_function(
            move |_, (x, y, radius, options): (f32, f32, f32, Option<Table>)| {
                const NAME: &str = "draw_circle";
                let (center, _) = area(NAME, x, y, radius, radius)?;
                let mut circle = HudCircle {
                    center,
                    radius,
                    color: Color32::WHITE,
                    outline: (Color32::TRANSPARENT, 0.0),
                };
                let mut outline_width = None;
                let mut world = false;
                read_options(
                    NAME,
                    options.as_ref(),
                    &["color", "outline", "outline_width", "world"],
                    |key, value| {
                        Ok(match key {
                            "color" => color(NAME, &value)?.map(|c| circle.color = c).is_some(),
                            "outline" => {
                                color(NAME, &value)?.map(|c| circle.outline.0 = c).is_some()
                            }
                            "world" => boolean(&value).map(|w| world = w).is_some(),
                            _ => number(NAME, key, &value, false)?
                                .map(|w| outline_width = Some(w))
                                .is_some(),
                        })
                    },
                )?;
                if circle.outline.0 != Color32::TRANSPARENT {
                    circle.outline.1 = outline_width.unwrap_or(DEFAULT_OUTLINE_WIDTH);
                }
                drawings.push(world, HudItem::Circle(circle));
                Ok(())
            },
        )?;
        globals.set("draw_circle", draw_circle)?;

        Ok(())
    }
}

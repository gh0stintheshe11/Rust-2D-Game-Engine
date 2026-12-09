//! Game UI widgets scripts draw every frame (immediate mode): buttons, text
//! fields, labels, sliders, checkboxes, dropdowns and lists, over the game
//! in the camera frame's pixels; and what they share: the layouts that place
//! widgets given no position (`ui_layout` ... `ui_end`), the style they're
//! drawn with (`ui_style`), popups drawn over everything else, and what each
//! widget remembers between frames, by its id.
//!
//! Every binding reads its arguments and options (which can run Lua code)
//! before borrowing the shared state, and calls no Lua while borrowing it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use egui::{Color32, Key, PointerButton};
use mlua::{IntoLuaMulti, Table, Value, Variadic};
use uuid::Uuid;

use super::LuaScripting;
use super::button_focus::{Captures, Focusing};
use super::ui_bindings::{area, boolean, color, number, read_options, string, ui_error};
use crate::input::{GamepadButton, InputHandler, TextEdit};
use crate::logger::LOGGER;
use crate::project::ProjectManager;
use crate::render::{
    HudButton, HudCircle, HudClip, HudItem, HudLabel, HudLine, HudRect, HudTextField, TextAlign,
};
use crate::render::{UiKind, ui_elements};

/// A rectangle: its top-left corner and its size, in the camera frame's
/// pixels.
pub(crate) type Area = ((f32, f32), (f32, f32));

/// Most rows an open dropdown's list shows at once unless its `rows`
/// option says otherwise; it scrolls through the others.
const DROPDOWN_ROWS: usize = 8;

/// Most layouts open at once.
const MAX_LAYOUTS: usize = 100;

/// Most characters a text field takes without `max_length`.
const DEFAULT_TEXT_FIELD_LENGTH: usize = 32;

/// Most characters `max_length` lets a text field take.
const MAX_TEXT_FIELD_LENGTH: usize = 1000;

/// Room between a widget's edge and text aligned to it.
const TEXT_PADDING: f32 = 10.0;

/// Whether a point is on a rectangle (its edges included).
pub(crate) fn contains(area: Area, point: (f32, f32)) -> bool {
    let ((x, y), (width, height)) = area;
    point.0 >= x && point.0 <= x + width && point.1 >= y && point.1 <= y + height
}

/// What widgets look like unless their options say otherwise; `ui_style`
/// changes it, for every widget drawn after.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UiStyle {
    /// Text height
    pub text_size: f32,
    pub text: Color32,
    /// The background of buttons, dropdowns and an open dropdown's list
    pub background: Color32,
    /// The background of what holds a value: text fields, lists, check
    /// boxes, a slider's track
    pub field: Color32,
    /// The background under the pointer, or with the focus
    pub hover: Color32,
    /// The background while pressed
    pub pressed: Color32,
    /// What's chosen: a slider's filled part, a checked box, a list's
    /// selected row
    pub accent: Color32,
    pub radius: f32,
    pub outline: (Color32, f32),
    /// The outline of the widget with the keyboard and gamepad focus
    pub focus: (Color32, f32),
    /// A widget's height in a layout
    pub height: f32,
    /// A widget's width in a row
    pub width: f32,
    /// A font file of the game; the default font when `None`
    pub font: Option<PathBuf>,
}

impl Default for UiStyle {
    fn default() -> Self {
        Self {
            text_size: 22.0,
            text: Color32::WHITE,
            background: Color32::from_rgba_unmultiplied_const(46, 52, 70, 230),
            field: Color32::from_rgba_unmultiplied_const(20, 24, 34, 230),
            hover: Color32::from_rgba_unmultiplied_const(66, 76, 102, 240),
            pressed: Color32::from_rgba_unmultiplied_const(34, 38, 52, 240),
            accent: Color32::from_rgb(90, 160, 255),
            radius: 8.0,
            outline: (
                Color32::from_rgba_unmultiplied_const(255, 255, 255, 64),
                1.5,
            ),
            focus: (
                Color32::from_rgba_unmultiplied_const(255, 255, 255, 220),
                3.0,
            ),
            height: 40.0,
            width: 120.0,
            font: None,
        }
    }
}

/// A layout widgets given no position go in, one after another: a column
/// (one under another) or a row (side by side).
#[derive(Debug)]
struct Layout {
    origin: (f32, f32),
    /// Its width: a column's widgets take it, a row's `columns` share it
    width: f32,
    row: bool,
    spacing: f32,
    padding: f32,
    /// A row's height
    row_height: f32,
    /// A row's widgets share its width equally
    columns: Option<u32>,
    /// Where the next widget goes, from the padding along the layout
    cursor: f32,
    /// How many widgets it holds
    count: u32,
    /// A row's tallest widget
    tallest: f32,
    /// The panel drawn behind it, and where it is among the frame's
    /// drawings: sized once the layout ends
    background: Option<(usize, HudRect)>,
    /// It's inside another layout, which goes on after it when it ends
    nested: bool,
}

impl Layout {
    /// The width inside its padding.
    fn inner_width(&self) -> f32 {
        (self.width - 2.0 * self.padding).max(0.0)
    }

    /// Where the next widget goes.
    fn next_origin(&self) -> (f32, f32) {
        if self.row {
            (
                self.origin.0 + self.padding + self.cursor,
                self.origin.1 + self.padding,
            )
        } else {
            (
                self.origin.0 + self.padding,
                self.origin.1 + self.padding + self.cursor,
            )
        }
    }

    /// How wide the next widget is unless it says: a column's width, a
    /// row's share of its width (with `columns`) or the style's width.
    fn next_width(&self, style: &UiStyle) -> f32 {
        if !self.row {
            return self.inner_width();
        }
        match self.columns {
            Some(columns) => {
                let gaps = self.spacing * columns.saturating_sub(1) as f32;
                ((self.inner_width() - gaps) / columns.max(1) as f32).max(0.0)
            }
            None => style.width,
        }
    }

    /// Where its next widget goes, `width` and `height` wide and high when
    /// given.
    fn place(&mut self, width: Option<f32>, height: Option<f32>, style: &UiStyle) -> Area {
        let default_height = if self.row {
            self.row_height
        } else {
            style.height
        };
        let size = (
            width.unwrap_or_else(|| self.next_width(style)),
            height.unwrap_or(default_height),
        );
        let area = (self.next_origin(), size);
        self.advance(size);
        area
    }

    /// Make room for something `size` big after what it holds.
    fn advance(&mut self, size: (f32, f32)) {
        let along = if self.row { size.0 } else { size.1 };
        self.cursor += along + self.spacing;
        self.count += 1;
        self.tallest = self.tallest.max(size.1);
    }

    /// How big it is, with what it holds.
    fn size(&self) -> (f32, f32) {
        let used = if self.count == 0 {
            self.cursor
        } else {
            self.cursor - self.spacing
        };
        if self.row {
            let width = if self.columns.is_some() {
                self.width
            } else {
                used + 2.0 * self.padding
            };
            (
                width,
                self.row_height.max(self.tallest) + 2.0 * self.padding,
            )
        } else {
            (self.width, used + 2.0 * self.padding)
        }
    }
}

/// What a widget remembers between frames.
#[derive(Clone, Debug, Default)]
struct WidgetState {
    /// A slider being dragged
    dragging: bool,
    /// A dropdown's list is open, this choice highlighted in it
    open: bool,
    highlighted: usize,
    /// How far a list is scrolled
    scroll: f32,
}

/// The widgets' shared state.
#[derive(Debug, Default)]
pub(crate) struct Ui {
    pub(crate) style: UiStyle,
    layouts: Vec<Layout>,
    /// What's drawn over everything else this frame (an open popup)
    overlay: Vec<HudItem>,
    widgets: HashMap<String, WidgetState>,
    /// The widgets drawn this frame: the others forget their state
    drawn: HashSet<String>,
    /// The popup on screen (drawn last frame) and its widget's id: the
    /// pointer on it is that widget's only
    popup: Option<(String, Area)>,
    /// The popup drawn this frame, on screen once the frame ends
    next_popup: Option<(String, Area)>,
    /// Esc or gamepad B was pressed this frame while a popup was on
    /// screen: it closes, and the game doesn't see the press
    popup_dismissed: bool,
    /// Problems already reported, so a frame's mistake doesn't flood the
    /// console
    pub(crate) reported: HashSet<String>,
}

impl Ui {
    /// Start a frame: no layout open, and widgets not drawn last frame
    /// forget their state.
    pub(crate) fn begin_frame(&mut self) {
        self.layouts.clear();
        self.overlay.clear();
        self.next_popup = None;
        let drawn = std::mem::take(&mut self.drawn);
        self.widgets.retain(|id, _| drawn.contains(id));
    }

    /// End a frame's scripts: the popup goes over what they drew, and is
    /// on screen. Returns a problem to report the first time it happens:
    /// layouts left open.
    pub(crate) fn end_frame(&mut self, hud: &mut Vec<HudItem>) -> Option<String> {
        hud.append(&mut self.overlay);
        self.popup = self.next_popup.take();
        self.popup_dismissed = false;
        let open = self.layouts.len();
        self.layouts.clear();
        if open == 0 {
            return None;
        }
        let problem = format!(
            "ui_layout: {} layout(s) not closed with ui_end this frame",
            open
        );
        self.reported.insert(problem.clone()).then_some(problem)
    }

    /// Forget everything: a game starts.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Start a frame's input, before the game sees it: Esc or gamepad B
    /// close the popup on screen, if any. Returns whether they do (the
    /// game mustn't see them then).
    pub(crate) fn dismiss_popup(&mut self, input: &InputHandler) -> bool {
        self.popup_dismissed = self.popup.is_some()
            && (input.is_key_just_pressed(Key::Escape)
                || input.is_gamepad_just_pressed(GamepadButton::East, None));
        self.popup_dismissed
    }

    /// The popup on screen, and its widget's id.
    pub(crate) fn popup(&self) -> Option<(&str, Area)> {
        self.popup
            .as_ref()
            .map(|(owner, area)| (owner.as_str(), *area))
    }

    /// Where a widget goes: `area` when given, else the next place of the
    /// innermost layout (`width` and `height` wide and high when given).
    fn place(
        &mut self,
        function: &str,
        area: Option<Area>,
        width: Option<f32>,
        height: Option<f32>,
    ) -> mlua::Result<Area> {
        if let Some(area) = area {
            return Ok(area);
        }
        let style = &self.style;
        match self.layouts.last_mut() {
            Some(layout) => Ok(layout.place(width, height, style)),
            None => Err(ui_error(
                function,
                "no place to put it: give x, y, width and height, or draw it between \
                 ui_layout and ui_end",
            )),
        }
    }

    /// Whether the pointer at `point` can reach widget `id`: not when it's
    /// on another widget's open popup.
    fn pointer_free(&self, id: &str, point: (f32, f32)) -> bool {
        self.popup
            .as_ref()
            .is_none_or(|(owner, area)| owner == id || !contains(*area, point))
    }

    /// Widget `id`'s state, kept since it's drawn this frame.
    fn state(&mut self, id: &str) -> &mut WidgetState {
        self.drawn.insert(id.to_string());
        self.widgets.entry(id.to_string()).or_default()
    }
}

/// How a widget is drawn and placed: the style, with its options' changes.
pub(crate) struct Look {
    pub text_size: f32,
    pub text: Color32,
    pub background: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub accent: Color32,
    pub radius: f32,
    pub outline: (Color32, f32),
    pub focus: (Color32, f32),
    pub font: Option<PathBuf>,
    /// Its size in a layout, when the options give it
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// It takes the focus when the widgets appear (an option of focusable
    /// widgets)
    pub default: bool,
}

/// The options every widget takes.
const LOOK_OPTIONS: [&str; 13] = [
    "width",
    "height",
    "size",
    "color",
    "background",
    "hover",
    "pressed",
    "accent",
    "radius",
    "outline",
    "outline_width",
    "focus",
    "font",
];

/// Read a widget's options: those every widget takes ([`LOOK_OPTIONS`]),
/// with `style` for what they don't change, and its own (`extra`): `default`
/// is read here, the others by `apply`. Read before anything is borrowed:
/// reading a table can run Lua code.
fn look(
    function: &str,
    style: &UiStyle,
    options: Option<&Table>,
    extra: &[&str],
    mut apply: impl FnMut(&str, Value) -> mlua::Result<bool>,
) -> mlua::Result<Look> {
    let mut look = Look {
        text_size: style.text_size,
        text: style.text,
        background: style.background,
        hover: style.hover,
        pressed: style.pressed,
        accent: style.accent,
        radius: style.radius,
        outline: style.outline,
        focus: style.focus,
        font: style.font.clone(),
        width: None,
        height: None,
        default: false,
    };
    let known: Vec<&str> = LOOK_OPTIONS.iter().chain(extra).copied().collect();
    let mut outline_width = None;
    read_options(function, options, &known, |key, value| {
        Ok(match key {
            "width" => number(function, key, &value, false)?
                .map(|w| look.width = Some(w))
                .is_some(),
            "height" => number(function, key, &value, false)?
                .map(|h| look.height = Some(h))
                .is_some(),
            "size" => number(function, key, &value, true)?
                .map(|s| look.text_size = s)
                .is_some(),
            "color" => color(function, &value)?.map(|c| look.text = c).is_some(),
            "background" => color(function, &value)?
                .map(|c| look.background = c)
                .is_some(),
            "hover" => color(function, &value)?.map(|c| look.hover = c).is_some(),
            "pressed" => color(function, &value)?.map(|c| look.pressed = c).is_some(),
            "accent" => color(function, &value)?.map(|c| look.accent = c).is_some(),
            "radius" => number(function, key, &value, false)?
                .map(|r| look.radius = r)
                .is_some(),
            "outline" => color(function, &value)?
                .map(|c| look.outline.0 = c)
                .is_some(),
            "outline_width" => number(function, key, &value, false)?
                .map(|w| outline_width = Some(w))
                .is_some(),
            "focus" => color(function, &value)?.map(|c| look.focus.0 = c).is_some(),
            "font" => string(&value)?
                .map(|font| look.font = Some(ProjectManager::resolve_asset_path(&font)))
                .is_some(),
            "default" => boolean(&value).map(|d| look.default = d).is_some(),
            _ => apply(key, value)?,
        })
    })?;
    if let Some(width) = outline_width {
        look.outline.1 = width;
    }
    Ok(look)
}

/// The arguments after a widget's own: where it goes (`x, y, width,
/// height`; none in a layout, which places it), then its options.
fn placement(function: &str, rest: Variadic<Value>) -> mlua::Result<(Option<Area>, Option<Table>)> {
    let mut rest = rest.into_iter();
    let to_number = |value: Option<Value>| match value {
        Some(Value::Integer(n)) => Ok(n as f32),
        Some(Value::Number(n)) => Ok(n as f32),
        other => Err(ui_error(
            function,
            format!(
                "expected x, y, width and height (numbers), got {}",
                other.map_or("nothing", |v| v.type_name())
            ),
        )),
    };
    let options = |value: Option<Value>| match value {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::Table(table)) => Ok(Some(table)),
        Some(other) => Err(ui_error(
            function,
            format!("expected an options table, got a {}", other.type_name()),
        )),
    };
    let first = rest.next();
    let found = match first {
        Some(Value::Integer(_) | Value::Number(_)) => {
            let x = to_number(first)?;
            let y = to_number(rest.next())?;
            let width = to_number(rest.next())?;
            let height = to_number(rest.next())?;
            (
                Some(area(function, x, y, width, height)?),
                options(rest.next())?,
            )
        }
        other => (None, options(other)?),
    };
    if rest.next().is_some() {
        return Err(ui_error(function, "too many arguments"));
    }
    Ok(found)
}

/// The focus of a widget drawn this frame.
struct Focus {
    focused: bool,
    /// Enter or gamepad A pressed it
    pressed: bool,
    /// The keys moved the focus this frame: it leaves the arrows alone
    navigated: bool,
}

fn rect(area: Area, color: Color32, radius: f32, outline: (Color32, f32)) -> HudItem {
    HudItem::Rect(HudRect {
        position: area.0,
        size: area.1,
        color,
        radius,
        outline,
    })
}

const NO_OUTLINE: (Color32, f32) = (Color32::TRANSPARENT, 0.0);

fn label(text: &str, area: Area, look: &Look, align: TextAlign, padding: f32) -> HudItem {
    HudItem::Label(HudLabel {
        text: text.to_string(),
        position: area.0,
        size: area.1,
        text_size: look.text_size,
        color: look.text,
        align,
        padding,
        font: look.font.clone(),
    })
}

/// The items of a Lua sequence of strings (or numbers), made into strings
/// one by one as they're shown: a long list costs what it shows.
struct Items {
    function: &'static str,
    table: Table,
    count: usize,
}

impl Items {
    fn new(function: &'static str, table: Table) -> Self {
        let count = table.raw_len();
        Self {
            function,
            table,
            count,
        }
    }

    /// The item at `index` (from 0). Raw access: no Lua code runs.
    fn get(&self, index: usize) -> mlua::Result<String> {
        match self.table.raw_get::<Value>(index + 1)? {
            Value::String(text) => Ok(text.to_str()?.to_string()),
            Value::Integer(n) => Ok(n.to_string()),
            Value::Number(n) => Ok(n.to_string()),
            other => Err(ui_error(
                self.function,
                format!(
                    "items must be strings, got a {} at {}",
                    other.type_name(),
                    index + 1
                ),
            )),
        }
    }
}

/// How far to scroll a view `height` high, scrolled `scroll` so far, to
/// show row `row` (`row_height` high): as little as needed.
fn scroll_to(row: usize, row_height: f32, height: f32, scroll: f32) -> f32 {
    let top = row as f32 * row_height;
    if top < scroll {
        top
    } else if top + row_height > scroll + height {
        top + row_height - height
    } else {
        scroll
    }
}

/// An item's index from Lua (from 1; nil for none) as an index from 0
/// among `count` items: `None` when nil or out of range.
fn chosen(index: Option<i64>, count: usize) -> Option<usize> {
    let index = usize::try_from(index?.checked_sub(1)?).ok()?;
    (index < count).then_some(index)
}

/// Whether the left button was pressed and released on `area` (a click),
/// released this frame, the pointer free to reach it.
fn clicked(input: &InputHandler, area: Area, free: bool) -> bool {
    free && contains(area, input.get_mouse_screen_pos())
        && input
            .get_mouse_press_screen_pos()
            .is_some_and(|press| contains(area, press))
        && input.is_mouse_button_just_released(PointerButton::Primary)
}

/// Presses this frame of the key and d-pad button moving a value up
/// (`more`), minus those moving it down (`less`), held keys repeating.
fn steps(input: &InputHandler, less: (Key, GamepadButton), more: (Key, GamepadButton)) -> i64 {
    let count = |(key, button): (Key, GamepadButton)| {
        i64::from(input.key_presses(key)) + i64::from(input.is_gamepad_just_pressed(button, None))
    };
    count(more) - count(less)
}

/// The align option: "left", "center" or "right".
fn align(function: &str, value: &Value) -> mlua::Result<Option<TextAlign>> {
    Ok(match string(value)?.as_deref() {
        Some("left") => Some(TextAlign::Left),
        Some("center") => Some(TextAlign::Center),
        Some("right") => Some(TextAlign::Right),
        Some(other) => {
            return Err(ui_error(
                function,
                format!(
                    "align is \"left\", \"center\" or \"right\", got {:?}",
                    other
                ),
            ));
        }
        None => None,
    })
}

/// What the widget bindings share (and the pass drawing UI elements).
#[derive(Clone)]
pub(crate) struct Shared {
    ui: Rc<RefCell<Ui>>,
    hud: Rc<RefCell<Vec<HudItem>>>,
    input: Rc<RefCell<InputHandler>>,
    focus: Rc<RefCell<super::button_focus::ButtonFocus>>,
}

impl Shared {
    /// The style, with `field` as the background for widgets holding a
    /// value.
    fn style(&self, field: bool) -> UiStyle {
        let mut style = self.ui.borrow().style.clone();
        if field {
            style.background = style.field;
        }
        style
    }

    /// A button: widget `name` for the focus, at `area`, labelled `text`
    /// and drawn with `look`. Returns whether it was clicked this frame
    /// (pressed and released with the left button on it, or pressed with
    /// Enter or gamepad A while it has the focus), whether it has the
    /// focus, and what draws it.
    fn button_widget(
        &self,
        (text, name): (String, &str),
        area: Area,
        look: &Look,
        can_focus: bool,
    ) -> (bool, bool, HudItem) {
        let focusing = Focusing {
            focusable: can_focus,
            default: look.default,
            captures: Captures::default(),
        };
        let focus = self.focus(name, area, focusing);
        let ui = self.ui.borrow();
        let input = self.input.borrow();
        let pointer = input.get_mouse_screen_pos();
        let hovered = ui.pointer_free(name, pointer) && contains(area, pointer);
        let armed = input
            .get_mouse_press_screen_pos()
            .is_some_and(|press| contains(area, press));
        let held = input.is_mouse_button_pressed(PointerButton::Primary);
        let clicked =
            hovered && armed && input.is_mouse_button_just_released(PointerButton::Primary);
        let background = if hovered && armed && held {
            look.pressed
        } else if hovered || focus.focused {
            look.hover
        } else {
            look.background
        };
        let item = HudItem::Button(HudButton {
            label: text,
            position: area.0,
            size: area.1,
            text_size: look.text_size,
            text_color: look.text,
            background,
            radius: look.radius,
            outline: if focus.focused {
                look.focus
            } else {
                look.outline
            },
            font: look.font.clone(),
        });
        (clicked || focus.pressed, focus.focused, item)
    }

    /// Take part in the focus as widget `id` placed at `area`.
    fn focus(&self, id: &str, area: Area, focusing: Focusing) -> Focus {
        let mut focus = self.focus.borrow_mut();
        let (focused, pressed) = focus.widget(id, area.0, area.1, focusing);
        Focus {
            focused,
            pressed,
            navigated: focus.navigated(),
        }
    }
}

fn focusable(default: bool, captures: Captures) -> Focusing {
    Focusing {
        focusable: true,
        default,
        captures,
    }
}

impl LuaScripting {
    pub(crate) fn register_widget_bindings(
        &mut self,
        input_handler: &Rc<RefCell<InputHandler>>,
    ) -> Result<(), mlua::Error> {
        let shared = Shared {
            ui: Rc::clone(&self.ui),
            hud: Rc::clone(&self.hud),
            input: Rc::clone(input_handler),
            focus: Rc::clone(&self.button_focus),
        };
        self.widgets = Some(shared.clone());
        let globals = self.lua.globals();
        globals.set("ui_clicked", self.ui_clicked_binding()?)?;
        globals.set("ui_style", self.ui_style(&shared)?)?;
        globals.set("ui_layout", self.ui_layout(&shared)?)?;
        globals.set("ui_end", self.ui_end(&shared)?)?;
        globals.set("ui_space", self.ui_space(&shared)?)?;
        globals.set("label", self.label(&shared)?)?;
        globals.set("button", self.button(&shared)?)?;
        globals.set("text_field", self.text_field(&shared)?)?;
        globals.set("slider", self.slider(&shared)?)?;
        globals.set("checkbox", self.checkbox(&shared)?)?;
        globals.set("dropdown", self.dropdown(&shared)?)?;
        globals.set("list", self.list(&shared)?)?;
        Ok(())
    }

    /// ui_style([options]): what widgets look like unless their options say
    /// otherwise, from now on (a new scene keeps it); without options, the
    /// engine's look again. Options: size, color, background, field, hover,
    /// pressed, accent, radius, outline, outline_width, focus, focus_width,
    /// font, height (a widget's in a layout), width (a widget's in a row).
    fn ui_style(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let ui = Rc::clone(&shared.ui);
        self.lua.create_function(move |_, options: Option<Table>| {
            const NAME: &str = "ui_style";
            let Some(options) = options else {
                ui.borrow_mut().style = UiStyle::default();
                return Ok(());
            };
            let mut style = ui.borrow().style.clone();
            let (mut field, mut focus_width) = (None, None);
            let look = look(
                NAME,
                &style,
                Some(&options),
                &["field", "focus_width"],
                |key, value| {
                    Ok(match key {
                        "field" => color(NAME, &value)?.map(|c| field = Some(c)).is_some(),
                        _ => number(NAME, key, &value, false)?
                            .map(|w| focus_width = Some(w))
                            .is_some(),
                    })
                },
            )?;
            style.text_size = look.text_size;
            style.text = look.text;
            style.background = look.background;
            style.field = field.unwrap_or(style.field);
            style.hover = look.hover;
            style.pressed = look.pressed;
            style.accent = look.accent;
            style.radius = look.radius;
            style.outline = look.outline;
            style.focus = (look.focus.0, focus_width.unwrap_or(style.focus.1));
            style.font = look.font;
            style.height = look.height.unwrap_or(style.height);
            style.width = look.width.unwrap_or(style.width);
            ui.borrow_mut().style = style;
            Ok(())
        })
    }

    /// ui_layout(x, y, width [, options]), or inside a layout
    /// ui_layout([options]): widgets drawn without a position until ui_end
    /// go in it, one after another. Options: direction ("column", the
    /// default, or "row"), spacing (8), padding (0), height (a row's; the
    /// style's widget height), columns (a row's widgets share its width),
    /// width (a layout's inside another), background, radius, outline,
    /// outline_width (a panel behind it).
    fn ui_layout(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let shared = shared.clone();
        self.lua.create_function(move |_, args: Variadic<Value>| {
            const NAME: &str = "ui_layout";
            let (area, options) = match args.first() {
                Some(Value::Integer(_) | Value::Number(_)) => {
                    let mut args = args.into_iter();
                    let mut number = |what: &str| match args.next() {
                        Some(Value::Integer(n)) => Ok(n as f32),
                        Some(Value::Number(n)) => Ok(n as f32),
                        _ => Err(ui_error(NAME, format!("expected {} (a number)", what))),
                    };
                    let (x, y, width) = (number("x")?, number("y")?, number("width")?);
                    let options = match args.next() {
                        None | Some(Value::Nil) => None,
                        Some(Value::Table(table)) => Some(table),
                        Some(other) => {
                            return Err(ui_error(
                                NAME,
                                format!("expected an options table, got a {}", other.type_name()),
                            ));
                        }
                    };
                    if args.next().is_some() {
                        return Err(ui_error(NAME, "too many arguments"));
                    }
                    (Some(area(NAME, x, y, width, 0.0)?), options)
                }
                None | Some(Value::Nil) if args.len() <= 1 => (None, None),
                Some(Value::Table(table)) if args.len() == 1 => (None, Some(table.clone())),
                _ => {
                    return Err(ui_error(
                        NAME,
                        "expected x, y and width (or nothing, inside a layout), then options",
                    ));
                }
            };
            let style = shared.style(false);
            let (mut row, mut spacing, mut padding) = (false, 8.0, 0.0);
            let (mut height, mut columns, mut width) = (None, None, None);
            let mut background = None;
            let (mut radius, mut outline, mut outline_width) = (style.radius, None, None);
            read_options(
                NAME,
                options.as_ref(),
                &[
                    "direction",
                    "spacing",
                    "padding",
                    "height",
                    "columns",
                    "width",
                    "background",
                    "radius",
                    "outline",
                    "outline_width",
                ],
                |key, value| {
                    Ok(match key {
                        "direction" => match string(&value)?.as_deref() {
                            Some("column") => {
                                row = false;
                                true
                            }
                            Some("row") => {
                                row = true;
                                true
                            }
                            Some(other) => {
                                return Err(ui_error(
                                    NAME,
                                    format!("direction is \"column\" or \"row\", got {:?}", other),
                                ));
                            }
                            None => false,
                        },
                        "spacing" => number(NAME, key, &value, false)?
                            .map(|s| spacing = s)
                            .is_some(),
                        "padding" => number(NAME, key, &value, false)?
                            .map(|p| padding = p)
                            .is_some(),
                        "height" => number(NAME, key, &value, false)?
                            .map(|h| height = Some(h))
                            .is_some(),
                        "columns" => number(NAME, key, &value, true)?
                            .map(|c| columns = Some(c.round().clamp(1.0, 1000.0) as u32))
                            .is_some(),
                        "width" => number(NAME, key, &value, false)?
                            .map(|w| width = Some(w))
                            .is_some(),
                        "background" => {
                            color(NAME, &value)?.map(|c| background = Some(c)).is_some()
                        }
                        "radius" => number(NAME, key, &value, false)?
                            .map(|r| radius = r)
                            .is_some(),
                        "outline" => color(NAME, &value)?.map(|c| outline = Some(c)).is_some(),
                        _ => number(NAME, key, &value, false)?
                            .map(|w| outline_width = Some(w))
                            .is_some(),
                    })
                },
            )?;
            let mut ui = shared.ui.borrow_mut();
            if ui.layouts.len() >= MAX_LAYOUTS {
                return Err(ui_error(
                    NAME,
                    format!(
                        "more than {} layouts open: end them with ui_end",
                        MAX_LAYOUTS
                    ),
                ));
            }
            // Inside another layout, it's that one's next widget
            let (origin, layout_width, nested) = match area {
                Some((origin, (width, _))) => (origin, width, false),
                None => {
                    let Some(parent) = ui.layouts.last() else {
                        return Err(ui_error(
                            NAME,
                            "give x, y and width: there's no layout to put this one in",
                        ));
                    };
                    let width = width.unwrap_or_else(|| parent.next_width(&style));
                    (parent.next_origin(), width, true)
                }
            };
            let background = background.map(|color| {
                let panel = HudRect {
                    position: origin,
                    size: (layout_width, 0.0),
                    color,
                    radius,
                    outline: match outline {
                        Some(color) => (color, outline_width.unwrap_or(2.0)),
                        None => NO_OUTLINE,
                    },
                };
                let mut hud = shared.hud.borrow_mut();
                hud.push(HudItem::Rect(panel.clone()));
                (hud.len() - 1, panel)
            });
            ui.layouts.push(Layout {
                origin,
                width: layout_width,
                row,
                spacing,
                padding,
                row_height: height.unwrap_or(style.height),
                columns,
                cursor: 0.0,
                count: 0,
                tallest: 0.0,
                background,
                nested,
            });
            Ok(())
        })
    }

    /// ui_end() -> width, height: close the innermost layout, this big; a
    /// layout it's in goes on after it.
    fn ui_end(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let shared = shared.clone();
        self.lua.create_function(move |_, ()| {
            let mut ui = shared.ui.borrow_mut();
            let Some(layout) = ui.layouts.pop() else {
                return Err(ui_error("ui_end", "no layout to end (ui_layout first)"));
            };
            let size = layout.size();
            if let Some((index, mut panel)) = layout.background {
                panel.size = size;
                if let Some(item) = shared.hud.borrow_mut().get_mut(index) {
                    *item = HudItem::Rect(panel);
                }
            }
            if layout.nested
                && let Some(parent) = ui.layouts.last_mut()
            {
                parent.advance(size);
            }
            Ok(size)
        })
    }

    /// ui_space([amount]): room in the innermost layout before its next
    /// widget, `amount` pixels (its spacing by default).
    fn ui_space(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let ui = Rc::clone(&shared.ui);
        self.lua.create_function(move |_, amount: Option<f32>| {
            const NAME: &str = "ui_space";
            if amount.is_some_and(|amount| !amount.is_finite() || amount < 0.0) {
                return Err(ui_error(NAME, "the amount must be at least 0"));
            }
            let mut ui = ui.borrow_mut();
            let Some(layout) = ui.layouts.last_mut() else {
                return Err(ui_error(
                    NAME,
                    "no layout to make room in (ui_layout first)",
                ));
            };
            layout.cursor += amount.unwrap_or(layout.spacing);
            Ok(())
        })
    }

    /// label(text [, x, y, width, height] [, options]): text in a widget's
    /// place, centered vertically. Options: align ("left", "center" or
    /// "right"), and those of every widget.
    fn label(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let shared = shared.clone();
        self.lua
            .create_function(move |_, (text, rest): (String, Variadic<Value>)| {
                const NAME: &str = "label";
                let (area, options) = placement(NAME, rest)?;
                let mut text_align = TextAlign::Left;
                let look = look(
                    NAME,
                    &shared.style(false),
                    options.as_ref(),
                    &["align"],
                    |_, value| Ok(align(NAME, &value)?.map(|a| text_align = a).is_some()),
                )?;
                let area = shared
                    .ui
                    .borrow_mut()
                    .place(NAME, area, look.width, look.height)?;
                shared
                    .hud
                    .borrow_mut()
                    .push(label(&text, area, &look, text_align, 0.0));
                Ok(())
            })
    }

    /// button(label [, x, y, width, height] [, options]) -> clicked,
    /// focused: clicked this frame (pressed and released with the left
    /// button on it, or pressed with Enter or gamepad A while it has the
    /// focus), and whether it has the keyboard and gamepad focus. Options:
    /// default (focused when the widgets appear), focusable (false keeps it
    /// out of the focus), id (who it is for the focus instead of its label),
    /// and those of every widget.
    fn button(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let shared = shared.clone();
        self.lua
            .create_function(move |_, (text, rest): (String, Variadic<Value>)| {
                const NAME: &str = "button";
                let (area, options) = placement(NAME, rest)?;
                let mut name = text.clone();
                let mut can_focus = true;
                let look = look(
                    NAME,
                    &shared.style(false),
                    options.as_ref(),
                    &["default", "focusable", "id"],
                    |key, value| {
                        Ok(match key {
                            "focusable" => boolean(&value).map(|f| can_focus = f).is_some(),
                            _ => string(&value)?.map(|id| name = id).is_some(),
                        })
                    },
                )?;
                let area = shared
                    .ui
                    .borrow_mut()
                    .place(NAME, area, look.width, look.height)?;
                let (clicked, focused, item) =
                    shared.button_widget((text, &name), area, &look, can_focus);
                shared.hud.borrow_mut().push(item);
                Ok((clicked, focused))
            })
    }

    /// text_field(id [, x, y, width, height] [, options]) -> text,
    /// submitted, focused: a box the player types into. The text is the
    /// script's: it passes it in (`text`) every frame and keeps what comes
    /// back. While the field has the focus (a click, Tab, the arrows up and
    /// down, or `default`), what's typed goes into it, the game doesn't see
    /// the keys, and Enter or gamepad A submit it; Esc or a click beside it
    /// leaves it. Options: text, placeholder, placeholder_color, max_length
    /// (characters, 32 by default), default, and those of every widget.
    fn text_field(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let shared = shared.clone();
        self.lua
            .create_function(move |_, (id, rest): (String, Variadic<Value>)| {
                const NAME: &str = "text_field";
                let (area, options) = placement(NAME, rest)?;
                let (mut text, mut placeholder) = (String::new(), String::new());
                let mut placeholder_color = None;
                let mut max_length = DEFAULT_TEXT_FIELD_LENGTH;
                let look = look(
                    NAME,
                    &shared.style(true),
                    options.as_ref(),
                    &[
                        "default",
                        "text",
                        "placeholder",
                        "placeholder_color",
                        "max_length",
                    ],
                    |key, value| {
                        Ok(match key {
                            "text" => string(&value)?.map(|t| text = t).is_some(),
                            "placeholder" => string(&value)?.map(|t| placeholder = t).is_some(),
                            "placeholder_color" => color(NAME, &value)?
                                .map(|c| placeholder_color = Some(c))
                                .is_some(),
                            _ => number(NAME, key, &value, true)?
                                .map(|length| {
                                    max_length = (length as usize).clamp(1, MAX_TEXT_FIELD_LENGTH)
                                })
                                .is_some(),
                        })
                    },
                )?;
                let area = shared
                    .ui
                    .borrow_mut()
                    .place(NAME, area, look.width, look.height)?;
                let captures = Captures {
                    horizontal: true,
                    vertical: false,
                    typing: true,
                };
                let focus = shared.focus(&id, area, focusable(look.default, captures));
                if focus.focused {
                    let mut length = text.chars().count();
                    for edit in shared.input.borrow().text_edits() {
                        match edit {
                            TextEdit::Typed(typed) => {
                                for character in typed.chars() {
                                    if length >= max_length {
                                        break;
                                    }
                                    text.push(character);
                                    length += 1;
                                }
                            }
                            TextEdit::Erased => {
                                if text.pop().is_some() {
                                    length -= 1;
                                }
                            }
                        }
                    }
                }
                shared
                    .hud
                    .borrow_mut()
                    .push(HudItem::TextField(HudTextField {
                        position: area.0,
                        size: area.1,
                        text: text.clone(),
                        placeholder,
                        text_size: look.text_size,
                        text_color: look.text,
                        placeholder_color: placeholder_color
                            .unwrap_or_else(|| look.text.gamma_multiply(110.0 / 255.0)),
                        background: look.background,
                        radius: look.radius,
                        outline: if focus.focused {
                            look.focus
                        } else {
                            look.outline
                        },
                        focused: focus.focused,
                        font: look.font,
                    }));
                Ok((text, focus.pressed, focus.focused))
            })
    }

    /// slider(id, value [, x, y, width, height] [, options]) -> value,
    /// changed: dragged with the mouse, or moved with the left and right
    /// arrows (or the d-pad) while it has the focus. Options: min (0), max
    /// (1), step (0: any value; the keys move it a twentieth of the range),
    /// default, and those of every widget.
    fn slider(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let shared = shared.clone();
        self.lua.create_function(
            move |_, (id, value, rest): (String, f64, Variadic<Value>)| {
                const NAME: &str = "slider";
                let (area, options) = placement(NAME, rest)?;
                let (mut min, mut max, mut step) = (0.0_f64, 1.0_f64, 0.0_f64);
                let look = look(
                    NAME,
                    &shared.style(true),
                    options.as_ref(),
                    &["default", "min", "max", "step"],
                    |key, value| {
                        let number = match value {
                            Value::Integer(n) => n as f64,
                            Value::Number(n) => n,
                            _ => return Ok(false),
                        };
                        if !number.is_finite() || (key == "step" && number < 0.0) {
                            return Err(ui_error(
                                NAME,
                                format!("{} must be a finite number (a step at least 0)", key),
                            ));
                        }
                        match key {
                            "min" => min = number,
                            "max" => max = number,
                            _ => step = number,
                        }
                        Ok(true)
                    },
                )?;
                if min >= max || !value.is_finite() {
                    return Err(ui_error(
                        NAME,
                        format!(
                            "the value must be finite and min below max, got {} from {} to {}",
                            value, min, max
                        ),
                    ));
                }
                let mut ui = shared.ui.borrow_mut();
                let area = ui.place(NAME, area, look.width, look.height)?;
                let captures = Captures {
                    horizontal: true,
                    ..Captures::default()
                };
                let focus = shared.focus(&id, area, focusable(look.default, captures));
                let input = shared.input.borrow();
                let pointer = input.get_mouse_screen_pos();
                let hovered = ui.pointer_free(&id, pointer) && contains(area, pointer);
                let state = ui.state(&id);
                if hovered && input.is_mouse_button_just_pressed(PointerButton::Primary) {
                    state.dragging = true;
                }
                if !input.is_mouse_button_pressed(PointerButton::Primary) {
                    state.dragging = false;
                }
                let dragging = state.dragging;
                drop(ui);

                let ((x, y), (width, height)) = area;
                let knob = (height * 0.3).clamp(4.0, 14.0);
                let (left, right) = (x + knob, (x + width - knob).max(x + knob + 1.0));
                // The script's value stands unless the player moves it
                let mut new = value.clamp(min, max);
                let mut moved = false;
                if dragging {
                    let along = ((pointer.0 - left) / (right - left)).clamp(0.0, 1.0);
                    new = min + f64::from(along) * (max - min);
                    moved = true;
                }
                if focus.focused && !focus.navigated {
                    let moves = steps(
                        &input,
                        (Key::ArrowLeft, GamepadButton::DPadLeft),
                        (Key::ArrowRight, GamepadButton::DPadRight),
                    );
                    if moves != 0 {
                        let unit = if step > 0.0 { step } else { (max - min) / 20.0 };
                        new += moves as f64 * unit;
                        moved = true;
                    }
                }
                drop(input);
                if moved && step > 0.0 {
                    new = min + ((new - min) / step).round() * step;
                }
                let new = new.clamp(min, max);

                let middle = y + height / 2.0;
                let at = left + ((new - min) / (max - min)) as f32 * (right - left);
                let mut hud = shared.hud.borrow_mut();
                let track = ((left, middle - 3.0), (right - left, 6.0));
                hud.push(rect(track, look.background, 3.0, look.outline));
                let filled = ((left, middle - 3.0), (at - left, 6.0));
                hud.push(rect(filled, look.accent, 3.0, NO_OUTLINE));
                let grown = if hovered || dragging { 1.15 } else { 1.0 };
                hud.push(HudItem::Circle(HudCircle {
                    center: (at, middle),
                    radius: knob * grown,
                    color: if dragging { look.pressed } else { look.text },
                    outline: if focus.focused {
                        look.focus
                    } else {
                        (look.accent, 2.0)
                    },
                }));
                Ok((new, new != value))
            },
        )
    }

    /// checkbox(id, label, checked [, x, y, width, height] [, options]) ->
    /// checked, changed: a box and its label; clicking either, or Enter or
    /// gamepad A while it has the focus, checks or unchecks it. Options:
    /// default, and those of every widget.
    fn checkbox(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let shared = shared.clone();
        self.lua.create_function(
            move |_, (id, text, checked, rest): (String, String, bool, Variadic<Value>)| {
                const NAME: &str = "checkbox";
                let (area, options) = placement(NAME, rest)?;
                let look = look(
                    NAME,
                    &shared.style(true),
                    options.as_ref(),
                    &["default"],
                    |_, _| Ok(false),
                )?;
                let mut ui = shared.ui.borrow_mut();
                let area = ui.place(NAME, area, look.width, look.height)?;
                let focus = shared.focus(&id, area, focusable(look.default, Captures::default()));
                let input = shared.input.borrow();
                let pointer = input.get_mouse_screen_pos();
                let free = ui.pointer_free(&id, pointer);
                let hovered = free && contains(area, pointer);
                let toggled = clicked(&input, area, free) || focus.pressed;
                drop(input);
                drop(ui);
                let checked = checked != toggled;

                let ((x, y), (width, height)) = area;
                let side = (height * 0.7).min(width).max(0.0);
                let tick = ((x, y + (height - side) / 2.0), (side, side));
                let background = if checked {
                    look.accent
                } else if hovered || focus.focused {
                    look.hover
                } else {
                    look.background
                };
                let outline = if focus.focused {
                    look.focus
                } else {
                    look.outline
                };
                let mut hud = shared.hud.borrow_mut();
                hud.push(rect(tick, background, look.radius.min(side / 3.0), outline));
                if checked {
                    let ((left, top), _) = tick;
                    let at = |u: f32, v: f32| (left + u * side, top + v * side);
                    for (from, to) in [
                        (at(0.22, 0.52), at(0.42, 0.72)),
                        (at(0.42, 0.72), at(0.78, 0.3)),
                    ] {
                        hud.push(HudItem::Line(HudLine {
                            from,
                            to,
                            color: look.text,
                            width: (side * 0.12).max(1.5),
                        }));
                    }
                }
                let gap = TEXT_PADDING;
                let text_area = ((x + side + gap, y), ((width - side - gap).max(0.0), height));
                hud.push(label(&text, text_area, &look, TextAlign::Left, 0.0));
                Ok((checked, toggled))
            },
        )
    }

    /// dropdown(id, choices, index [, x, y, width, height] [, options]) ->
    /// index, changed: the choice at `index` (from 1; nil for none), and the
    /// list of them all, opened by a click or by Enter or gamepad A while it
    /// has the focus. In the list, a click or Enter chooses, the up and down
    /// arrows (or the d-pad) move through it, the wheel scrolls it, and Esc
    /// or a click elsewhere closes it. Options: placeholder (shown without
    /// a choice), rows (most rows the list shows at once, 8), default, and
    /// those of every widget.
    fn dropdown(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let shared = shared.clone();
        self.lua.create_function(
            move |_, (id, choices, index, rest): (String, Table, Option<i64>, Variadic<Value>)| {
                const NAME: &str = "dropdown";
                let (area, options) = placement(NAME, rest)?;
                let choices = Items::new(NAME, choices);
                let mut placeholder = String::new();
                let mut max_rows = DROPDOWN_ROWS;
                let look = look(
                    NAME,
                    &shared.style(false),
                    options.as_ref(),
                    &["default", "placeholder", "rows"],
                    |key, value| {
                        Ok(match key {
                            "placeholder" => {
                                string(&value)?.map(|text| placeholder = text).is_some()
                            }
                            _ => number(NAME, key, &value, true)?
                                .map(|rows| max_rows = (rows as usize).max(1))
                                .is_some(),
                        })
                    },
                )?;
                let count = choices.count;
                let before = chosen(index, count);
                let mut index = before;
                let mut ui = shared.ui.borrow_mut();
                let area = ui.place(NAME, area, look.width, look.height)?;
                let was_open = ui.state(&id).open;
                let captures = Captures {
                    vertical: was_open,
                    ..Captures::default()
                };
                let focus = shared.focus(&id, area, focusable(look.default, captures));
                let input = shared.input.borrow();
                let pointer = input.get_mouse_screen_pos();
                let free = ui.pointer_free(&id, pointer);
                let hovered = free && contains(area, pointer);
                let ((x, y), (width, height)) = area;
                let row_height = height.max(1.0);
                let rows = count.min(max_rows);
                let list = ((x, y + height), (width, row_height * rows as f32));
                let farthest = row_height * count.saturating_sub(rows) as f32;
                let last = count.saturating_sub(1);
                let dismissed = ui.popup_dismissed;
                let state = ui.state(&id);
                if state.open {
                    if contains(list, pointer) {
                        state.scroll -= input.get_scroll_screen_delta().1;
                    }
                    state.scroll = state.scroll.clamp(0.0, farthest);
                    let hovered_row = contains(list, pointer)
                        .then(|| ((pointer.1 - list.0.1 + state.scroll) / row_height) as usize)
                        .filter(|row| *row < count);
                    let pointer_moved = input
                        .get_mouse_delta()
                        .is_some_and(|delta| delta != egui::Vec2::ZERO);
                    if let Some(row) = hovered_row
                        && pointer_moved
                    {
                        state.highlighted = row;
                    }
                    if focus.focused && !focus.navigated {
                        let moves = steps(
                            &input,
                            (Key::ArrowUp, GamepadButton::DPadUp),
                            (Key::ArrowDown, GamepadButton::DPadDown),
                        );
                        if moves != 0 {
                            let moved = state.highlighted as i64 + moves;
                            state.highlighted = moved.clamp(0, last as i64) as usize;
                            state.scroll =
                                scroll_to(state.highlighted, row_height, list.1.1, state.scroll);
                        }
                    }
                    let released_on_list = input
                        .is_mouse_button_just_released(PointerButton::Primary)
                        && input
                            .get_mouse_press_screen_pos()
                            .is_some_and(|press| contains(list, press));
                    let pressed_elsewhere = input
                        .is_mouse_button_just_pressed(PointerButton::Primary)
                        && !contains(list, pointer)
                        && !contains(area, pointer);
                    if let Some(row) = released_on_list.then_some(hovered_row).flatten() {
                        index = Some(row);
                        state.open = false;
                    } else if focus.pressed && count > 0 {
                        index = Some(state.highlighted.min(last));
                        state.open = false;
                    } else if pressed_elsewhere
                        || clicked(&input, area, free)
                        || dismissed
                        || (!focus.focused && focus.navigated)
                    {
                        state.open = false;
                    }
                } else if clicked(&input, area, free) || focus.pressed {
                    state.open = true;
                    state.highlighted = index.unwrap_or(0);
                    // The choice in the middle of the list, when it can be
                    let middle =
                        state.highlighted as f32 * row_height - (list.1.1 - row_height) / 2.0;
                    state.scroll = middle.clamp(0.0, farthest);
                }
                let (open, highlighted, scroll) = (state.open, state.highlighted, state.scroll);
                drop(input);
                if open {
                    ui.next_popup = Some((id.clone(), list));
                }
                drop(ui);
                // An open list keeps the up and down arrows from the focus
                shared.focus.borrow_mut().recapture(Captures {
                    vertical: open,
                    ..Captures::default()
                });

                let background = if open {
                    look.pressed
                } else if hovered || focus.focused {
                    look.hover
                } else {
                    look.background
                };
                let outline = if focus.focused {
                    look.focus
                } else {
                    look.outline
                };
                let chevron = (height * 0.15).clamp(3.0, 8.0);
                let text_area = ((x, y), ((width - 3.0 * chevron - 8.0).max(0.0), height));
                let mut shown = match index {
                    Some(index) => label(
                        &choices.get(index)?,
                        text_area,
                        &look,
                        TextAlign::Left,
                        TEXT_PADDING,
                    ),
                    None => label(
                        &placeholder,
                        text_area,
                        &look,
                        TextAlign::Left,
                        TEXT_PADDING,
                    ),
                };
                if index.is_none()
                    && let HudItem::Label(shown) = &mut shown
                {
                    shown.color = look.text.gamma_multiply(0.5);
                }
                let (cx, cy) = (x + width - 2.0 * chevron - 6.0, y + height / 2.0);
                let (top, bottom) = if open {
                    (cy + chevron / 2.0, cy - chevron / 2.0)
                } else {
                    (cy - chevron / 2.0, cy + chevron / 2.0)
                };
                let mut hud = shared.hud.borrow_mut();
                hud.push(rect(area, background, look.radius, outline));
                hud.push(shown);
                for (from, to) in [
                    ((cx - chevron, top), (cx, bottom)),
                    ((cx, bottom), (cx + chevron, top)),
                ] {
                    hud.push(HudItem::Line(HudLine {
                        from,
                        to,
                        color: look.text,
                        width: 2.0,
                    }));
                }
                drop(hud);
                if open {
                    // Over everything else drawn this frame, the rows in view,
                    // on their background made opaque: what's under it doesn't
                    // show through
                    let mut popup = vec![
                        rect(list, look.background.to_opaque(), look.radius, look.outline),
                        HudItem::Clip(Some(HudClip {
                            position: list.0,
                            size: list.1,
                        })),
                    ];
                    let first = (scroll / row_height) as usize;
                    for row in (first..count).take(rows + 1) {
                        let row_area = (
                            (x, list.0.1 + row as f32 * row_height - scroll),
                            (width, row_height),
                        );
                        if row == highlighted {
                            popup.push(rect(row_area, look.hover, look.radius, NO_OUTLINE));
                        }
                        let mut text = label(
                            &choices.get(row)?,
                            row_area,
                            &look,
                            TextAlign::Left,
                            TEXT_PADDING,
                        );
                        if Some(row) == index
                            && let HudItem::Label(text) = &mut text
                        {
                            text.color = look.accent;
                        }
                        popup.push(text);
                    }
                    if farthest > 0.0 {
                        popup.push(scrollbar(list, scroll, farthest, look.outline.0));
                    }
                    popup.push(HudItem::Clip(None));
                    shared.ui.borrow_mut().overlay.append(&mut popup);
                }
                Ok((index.map(|index| index as i64 + 1), index != before))
            },
        )
    }

    /// list(id, items, index [, x, y, width, height] [, options]) -> index,
    /// changed: rows of items, the one at `index` selected (from 1; nil for
    /// none), scrolled by the mouse wheel; a click selects a row, and so do
    /// the up and down arrows (or the d-pad) while it has the focus. Only
    /// the rows in view are read. Options: row_height (1.6 text heights),
    /// default, and those of every widget.
    fn list(&self, shared: &Shared) -> mlua::Result<mlua::Function> {
        let shared = shared.clone();
        self.lua.create_function(
            move |_, (id, entries, index, rest): (String, Table, Option<i64>, Variadic<Value>)| {
                const NAME: &str = "list";
                let (area, options) = placement(NAME, rest)?;
                let entries = Items::new(NAME, entries);
                let mut row_height = None;
                let look = look(
                    NAME,
                    &shared.style(true),
                    options.as_ref(),
                    &["default", "row_height"],
                    |key, value| {
                        Ok(number(NAME, key, &value, true)?
                            .map(|h| row_height = Some(h))
                            .is_some())
                    },
                )?;
                let row_height = row_height.unwrap_or(look.text_size * 1.6);
                let count = entries.count;
                let before = chosen(index, count);
                let mut index = before;
                let mut ui = shared.ui.borrow_mut();
                let area = ui.place(NAME, area, look.width, look.height)?;
                let captures = Captures {
                    vertical: true,
                    ..Captures::default()
                };
                let focus = shared.focus(&id, area, focusable(look.default, captures));
                let input = shared.input.borrow();
                let pointer = input.get_mouse_screen_pos();
                let free = ui.pointer_free(&id, pointer);
                let hovered = free && contains(area, pointer);
                let ((x, y), (width, height)) = area;
                let content = row_height * count as f32;
                let farthest = (content - height).max(0.0);
                let state = ui.state(&id);
                if hovered {
                    state.scroll -= input.get_scroll_screen_delta().1;
                }
                if clicked(&input, area, free) {
                    let row = ((pointer.1 - y + state.scroll) / row_height) as usize;
                    if row < count {
                        index = Some(row);
                    }
                }
                if focus.focused && !focus.navigated && count > 0 {
                    let moves = steps(
                        &input,
                        (Key::ArrowUp, GamepadButton::DPadUp),
                        (Key::ArrowDown, GamepadButton::DPadDown),
                    );
                    if moves != 0 {
                        let last = count as i64 - 1;
                        let to = match index {
                            None if moves < 0 => last,
                            None => moves - 1,
                            Some(index) => index as i64 + moves,
                        };
                        let to = to.clamp(0, last) as usize;
                        index = Some(to);
                        state.scroll = scroll_to(to, row_height, height, state.scroll);
                    }
                }
                state.scroll = state.scroll.clamp(0.0, farthest);
                let scroll = state.scroll;
                drop(input);
                drop(ui);

                let mut hud = shared.hud.borrow_mut();
                hud.push(rect(area, look.background, look.radius, NO_OUTLINE));
                hud.push(HudItem::Clip(Some(HudClip {
                    position: (x, y),
                    size: (width, height),
                })));
                let first = (scroll / row_height) as usize;
                let shown = (height / row_height).ceil() as usize + 1;
                let hovered_row = hovered
                    .then(|| ((pointer.1 - y + scroll) / row_height) as usize)
                    .filter(|row| *row < count);
                for row in (first..count).take(shown) {
                    let row_area = (
                        (x, y + row as f32 * row_height - scroll),
                        (width, row_height),
                    );
                    let highlight = if Some(row) == index {
                        Some(look.accent.gamma_multiply(0.6))
                    } else if Some(row) == hovered_row {
                        Some(look.hover)
                    } else {
                        None
                    };
                    if let Some(color) = highlight {
                        hud.push(rect(row_area, color, 0.0, NO_OUTLINE));
                    }
                    let entry = entries.get(row)?;
                    hud.push(label(
                        &entry,
                        row_area,
                        &look,
                        TextAlign::Left,
                        TEXT_PADDING,
                    ));
                }
                if farthest > 0.0 {
                    hud.push(scrollbar(area, scroll, farthest, look.outline.0));
                }
                hud.push(HudItem::Clip(None));
                let outline = if focus.focused {
                    look.focus
                } else {
                    look.outline
                };
                hud.push(rect(area, Color32::TRANSPARENT, look.radius, outline));
                Ok((index.map(|index| index as i64 + 1), index != before))
            },
        )
    }
}

/// The thumb of a scrollbar along the right edge of `area`, scrolled
/// `scroll` of `farthest`.
impl LuaScripting {
    /// ui_clicked(scene_id, entity_id) -> whether the entity, a button UI
    /// element, was clicked since scripts last ran.
    fn ui_clicked_binding(&self) -> mlua::Result<mlua::Function> {
        let clicks = Rc::clone(&self.ui_clicks);
        self.lua
            .create_function(move |_, (scene_id, entity_id): (String, String)| {
                super::parse_uuid(&scene_id, "scene")?;
                let entity = super::parse_uuid(&entity_id, "entity")?;
                Ok(clicks.borrow().contains(&entity))
            })
    }

    /// Draw the scene's UI elements (see `render::ui_elements`) under what
    /// scripts drew this frame: their buttons work as scripts' do (the
    /// pointer, the focus, Enter and gamepad A), and the ones clicked
    /// call their scripts' `on_click(scene_id, entity_id)` and answer
    /// `ui_clicked` until scripts next run.
    pub(crate) fn draw_ui_elements(&mut self, scene_id: Uuid) {
        let (Some(shared), Some(manager)) = (self.widgets.clone(), self.scene_manager.clone())
        else {
            return;
        };
        let (elements, problems) = match manager.borrow().get_scene(scene_id) {
            Some(scene) => ui_elements(scene, false),
            None => return,
        };
        for problem in problems {
            if self.ui.borrow_mut().reported.insert(problem.clone()) {
                LOGGER.warning(problem);
            }
        }
        let style = UiStyle::default();
        let mut items = Vec::new();
        let mut clicked = Vec::new();
        for element in &elements {
            if element.kind != UiKind::Button {
                items.extend(element.items());
                continue;
            }
            // Hovered and pressed: the background lighter and darker
            let look = Look {
                text_size: element.text_size,
                text: element.text_color,
                background: element.background,
                hover: lighter(element.background, style.hover, style.background),
                pressed: lighter(element.background, style.pressed, style.background),
                accent: element.accent,
                radius: element.radius,
                outline: element.outline,
                focus: style.focus,
                font: None,
                width: None,
                height: None,
                default: element.default_focus,
            };
            let name = format!("ui:{}", element.entity);
            let (was_clicked, _, item) = shared.button_widget(
                (element.text.clone(), &name),
                element.area(),
                &look,
                element.focusable,
            );
            items.push(item);
            if was_clicked {
                clicked.push(element.entity);
            }
        }
        if !items.is_empty() {
            shared.hud.borrow_mut().splice(0..0, items);
        }
        *self.ui_clicks.borrow_mut() = clicked.iter().copied().collect();
        self.dispatch_clicks(scene_id, &clicked);
    }

    /// Call `on_click(scene_id, entity_id)` in the scripts of the buttons
    /// clicked.
    fn dispatch_clicks(&mut self, scene_id: Uuid, clicked: &[Uuid]) {
        let Some(manager) = self.scene_manager.clone() else {
            return;
        };
        for entity in clicked {
            let scripts = manager
                .borrow()
                .get_scene(scene_id)
                .and_then(|scene| scene.get_entity(*entity).ok())
                .map(|entity| entity.scripts.clone())
                .unwrap_or_default();
            let args = self
                .lua_id(scene_id)
                .and_then(|scene| (scene, self.lua_id(*entity)?).into_lua_multi(&self.lua));
            let Ok(args) = args else {
                continue;
            };
            for path in &scripts {
                let script = self.runner.ensure_loaded(&self.lua, path);
                let key = super::instances::InstanceKey {
                    entity: *entity,
                    script,
                };
                let result =
                    self.runner
                        .call_function(&self.lua, key, scene_id, "on_click", args.clone());
                if let Err(error) = result {
                    LOGGER.error(format!(
                        "Script on_click error for entity {} ({}): {}",
                        entity,
                        path.display(),
                        error
                    ));
                }
            }
        }
    }
}

/// A button's background hovered or pressed: `background` changed as the
/// engine's look changes its own (`from` to `to`), channel by channel.
fn lighter(background: Color32, to: Color32, from: Color32) -> Color32 {
    let channel = |index: usize| {
        let (b, t, f) = (
            f32::from(background[index]),
            f32::from(to[index]),
            f32::from(from[index]),
        );
        (b + t - f).clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_premultiplied(channel(0), channel(1), channel(2), background[3])
}

fn scrollbar(area: Area, scroll: f32, farthest: f32, color: Color32) -> HudItem {
    let ((x, y), (width, height)) = area;
    let content = height + farthest;
    let bar = (height * height / content).max(8.0).min(height);
    let top = y + scroll / farthest * (height - bar);
    rect(((x + width - 6.0, top), (4.0, bar)), color, 2.0, NO_OUTLINE)
}

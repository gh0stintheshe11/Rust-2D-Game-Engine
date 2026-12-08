//! Keyboard and gamepad focus for the widgets scripts draw: buttons, text
//! fields, sliders, checkboxes, dropdowns and lists.
//!
//! They're immediate mode: a frame's input can't wait for the frame's
//! widgets to be drawn. So the focus moves among the widgets drawn in the
//! previous frame, before scripts run, and those drawn this frame ask
//! whether they're focused, and whether Enter or gamepad A pressed them
//! (a field: submitted it). A focused widget can keep some of the keys
//! that move the focus for itself ([`Captures`]): a slider the left and
//! right arrows, a list the up and down ones. An open popup (a dropdown's
//! list) takes the pointer from the widgets under it.

use super::widgets::{Area, contains};
use crate::input::{GamepadAxis, GamepadButton, InputHandler};
use egui::{Key, PointerButton};

/// The left stick moves the focus once it's pushed this far (and again
/// only after it came back).
const STICK_THRESHOLD: f32 = 0.5;

/// What a focused widget keeps for itself among the keys and gamepad
/// buttons that move the focus, and whether it takes the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Captures {
    /// The left and right arrows and the d-pad's (a slider's value)
    pub horizontal: bool,
    /// The up and down ones (a list's selection, an open dropdown's)
    pub vertical: bool,
    /// Typed into: the game doesn't see the keyboard while it's focused,
    /// Esc leaves it, and only a click focuses it (not the mouse passing
    /// over it)
    pub typing: bool,
}

/// How a widget takes part in the focus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Focusing {
    /// Keyboard and gamepad can focus it
    pub focusable: bool,
    /// It takes the focus when the widgets appear and none has it
    pub default: bool,
    pub captures: Captures,
}

/// A widget as drawn in a frame.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    /// Its `id` option, or its label
    name: String,
    /// The name, numbered when several widgets of a frame share it
    key: String,
    position: (f32, f32),
    size: (f32, f32),
    focusing: Focusing,
}

impl Target {
    fn contains(&self, point: (f32, f32)) -> bool {
        contains((self.position, self.size), point)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Previous,
    Next,
}

/// Which widget has the focus, and those it moves among.
#[derive(Debug, Default)]
pub(crate) struct ButtonFocus {
    // The widgets drawn so far this frame
    drawn: Vec<Target>,
    focused: Option<String>,
    // The widget Enter or gamepad A pressed this frame
    pressed: Option<String>,
    // Where the left stick pointed last frame: -1 back, 1 forward, 0 neither
    stick: i8,
    // A text field has the keyboard this frame: it had the focus when the
    // frame began, or has it now
    typing: bool,
    // The keys, d-pad or stick moved the focus this frame
    navigated: bool,
}

impl ButtonFocus {
    /// Start a frame, before scripts run: move the focus among the
    /// focusable widgets drawn last frame. It stays on its widget while
    /// that one is drawn, or goes to the default one. The mouse moving
    /// over a widget focuses it (over `popup`, an open popup: its widget,
    /// named first); the arrow keys, Tab and Shift+Tab, the d-pad and the
    /// left stick move it to the previous or next widget, wrapping around;
    /// Enter and gamepad A press the focused widget.
    pub(crate) fn begin_frame(&mut self, input: &InputHandler, popup: Option<(&str, Area)>) {
        let previous = std::mem::take(&mut self.drawn);
        self.pressed = None;
        self.navigated = false;
        let stick = stick_direction(input);
        let stick_step = match stick {
            _ if stick == self.stick => None,
            -1 => Some(Step::Previous),
            1 => Some(Step::Next),
            _ => None,
        };
        self.stick = stick;

        let targets: Vec<&Target> = previous
            .iter()
            .filter(|target| target.focusing.focusable)
            .collect();
        let mut index = self
            .focused
            .as_ref()
            .and_then(|key| targets.iter().position(|target| &target.key == key));
        let captures = |index: Option<usize>| {
            index.map_or(Captures::default(), |index| {
                targets[index].focusing.captures
            })
        };
        let was_typing = captures(index).typing;
        self.typing = was_typing;
        if targets.is_empty() {
            self.focused = None;
            return;
        }
        index = index.or_else(|| targets.iter().position(|target| target.focusing.default));
        let pointer = input.get_mouse_screen_pos();
        let moved = input
            .get_mouse_delta()
            .is_some_and(|delta| delta != egui::Vec2::ZERO);
        // The widget the pointer is on: an open popup's, over those under
        // it. Passing over a field doesn't focus it, only a click does
        let on_popup = popup.filter(|(_, area)| contains(*area, pointer));
        let under = |passing: bool| match on_popup {
            Some((owner, _)) => targets.iter().position(|target| target.key == owner),
            None => targets.iter().position(|target| {
                target.contains(pointer) && !(passing && target.focusing.captures.typing)
            }),
        };
        // The mouse passing over a widget focuses it; a click focuses a
        // widget or a field, and a click beside them leaves a field
        if moved && let Some(hovered) = under(true) {
            index = Some(hovered);
        }
        if input.is_mouse_button_just_pressed(PointerButton::Primary) {
            match under(false) {
                Some(clicked) => index = Some(clicked),
                None if was_typing && on_popup.is_none() => index = None,
                None => {}
            }
        }
        // Esc leaves a text field
        if captures(index).typing && input.is_key_just_pressed(Key::Escape) {
            index = None;
        }
        let kept = captures(index);
        let stick_step = stick_step.filter(|_| !(kept.horizontal || kept.vertical));
        if let Some(step) = keyboard_step(input, kept)
            .or_else(|| gamepad_step(input, kept))
            .or(stick_step)
        {
            let count = targets.len();
            index = Some(match (index, step) {
                (None, Step::Next) => 0,
                (None, Step::Previous) => count - 1,
                (Some(index), Step::Next) => (index + 1) % count,
                (Some(index), Step::Previous) => (index + count - 1) % count,
            });
            self.navigated = true;
        }
        self.focused = index.map(|index| targets[index].key.clone());
        self.typing |= captures(index).typing;
        let press = input.is_key_just_pressed(Key::Enter)
            || input.is_gamepad_just_pressed(GamepadButton::South, None);
        if press {
            self.pressed = self.focused.clone();
        }
    }

    /// Whether a text field has the keyboard this frame (had the focus
    /// when the frame began, or has it now): the game doesn't see the keys.
    pub(crate) fn typing(&self) -> bool {
        self.typing
    }

    /// Whether the keys, d-pad or stick moved the focus this frame: the
    /// widget it moved to leaves this frame's arrows alone (they brought
    /// it there).
    pub(crate) fn navigated(&self) -> bool {
        self.navigated
    }

    /// The keys the widget drawn last keeps from now on: what it captures
    /// changed with this frame's input (a dropdown opened or closed).
    pub(crate) fn recapture(&mut self, captures: Captures) {
        if let Some(target) = self.drawn.last_mut() {
            target.focusing.captures = captures;
        }
    }

    /// A widget drawn this frame: whether it has the focus, and whether
    /// Enter or gamepad A pressed it. `name` is its id (or a button's
    /// label).
    pub(crate) fn widget(
        &mut self,
        name: &str,
        position: (f32, f32),
        size: (f32, f32),
        focusing: Focusing,
    ) -> (bool, bool) {
        let same_name = self
            .drawn
            .iter()
            .filter(|target| target.name == name)
            .count();
        let key = match same_name {
            0 => name.to_string(),
            n => format!("{}\u{1f}{}", name, n),
        };
        let focused = focusing.focusable && self.focused.as_ref() == Some(&key);
        let pressed = focused && self.pressed.as_ref() == Some(&key);
        self.drawn.push(Target {
            name: name.to_string(),
            key,
            position,
            size,
            focusing,
        });
        (focused, pressed)
    }
}

/// Where the keys move the focus: not with the arrows the focused widget
/// keeps (`kept`); Tab always.
fn keyboard_step(input: &InputHandler, kept: Captures) -> Option<Step> {
    let pressed = |key| input.is_key_just_pressed(key);
    let sideways = |key| !kept.horizontal && pressed(key);
    let upwards = |key| !kept.vertical && pressed(key);
    let tab = pressed(Key::Tab);
    let shift = input.modifiers().shift;
    if upwards(Key::ArrowUp) || sideways(Key::ArrowLeft) || (tab && shift) {
        Some(Step::Previous)
    } else if upwards(Key::ArrowDown) || sideways(Key::ArrowRight) || tab {
        Some(Step::Next)
    } else {
        None
    }
}

/// Where the d-pad moves the focus: not along the directions the focused
/// widget keeps.
fn gamepad_step(input: &InputHandler, kept: Captures) -> Option<Step> {
    let pressed = |button| input.is_gamepad_just_pressed(button, None);
    let sideways = |button| !kept.horizontal && pressed(button);
    let upwards = |button| !kept.vertical && pressed(button);
    if upwards(GamepadButton::DPadUp) || sideways(GamepadButton::DPadLeft) {
        Some(Step::Previous)
    } else if upwards(GamepadButton::DPadDown) || sideways(GamepadButton::DPadRight) {
        Some(Step::Next)
    } else {
        None
    }
}

/// Where the left stick points: up or left is back (-1), down or right
/// forward (1), along whichever axis it's pushed further.
fn stick_direction(input: &InputHandler) -> i8 {
    let x = input.gamepad_axis(GamepadAxis::LeftStickX, None);
    let y = input.gamepad_axis(GamepadAxis::LeftStickY, None);
    let value = if y.abs() >= x.abs() { y } else { x };
    if value > STICK_THRESHOLD {
        1
    } else if value < -STICK_THRESHOLD {
        -1
    } else {
        0
    }
}

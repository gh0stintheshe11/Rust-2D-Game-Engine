//! What scripts ask of the window the game is in: `quit`, fullscreen, its
//! size, and the mouse cursor over the game (see [`GameWindow`]).

use egui::{CursorIcon, Rect, Vec2, ViewportCommand};

use super::LuaScripting;
use crate::logger::LOGGER;
use crate::project::DisplaySettings;

/// The cursors `set_cursor` takes, by name: `"none"` hides it (a game can
/// draw its own at `get_mouse_screen_position()`).
pub const CURSORS: [(&str, CursorIcon); 11] = [
    ("default", CursorIcon::Default),
    ("none", CursorIcon::None),
    ("pointer", CursorIcon::PointingHand),
    ("crosshair", CursorIcon::Crosshair),
    ("text", CursorIcon::Text),
    ("grab", CursorIcon::Grab),
    ("grabbing", CursorIcon::Grabbing),
    ("move", CursorIcon::Move),
    ("not_allowed", CursorIcon::NotAllowed),
    ("wait", CursorIcon::Wait),
    ("help", CursorIcon::Help),
];

/// What scripts ask of the game's window, and what they're told about it.
/// The runtime applies the requests once a frame ([`apply`](Self::apply)):
/// to the window, when the game has it to itself (an exported game), or
/// else (the editor) only to what scripts are told.
#[derive(Debug, Default)]
pub(crate) struct GameWindow {
    /// `quit()` was called this session
    quit: bool,
    /// Asked for, not applied yet
    fullscreen_request: Option<bool>,
    size_request: Option<Vec2>,
    /// What `is_fullscreen` and `get_window_size` say when nothing's asked
    fullscreen: bool,
    size: Vec2,
    /// In the editor, a script set the size (it's no longer the game view's)
    size_set: bool,
    /// A game's own window as last seen, to tell its changes (a request
    /// applied, the player resizing it) from requests not applied yet
    seen: Option<(bool, Vec2)>,
    /// In the editor, the console was told that window requests don't
    /// change its window
    told: bool,
    /// The mouse cursor while it's over the game
    cursor: CursorIcon,
}

impl GameWindow {
    pub(crate) fn quit_requested(&self) -> bool {
        self.quit
    }

    /// The cursor scripts set, unless it's the default one.
    pub(crate) fn cursor(&self) -> Option<CursorIcon> {
        (self.cursor != CursorIcon::Default).then_some(self.cursor)
    }

    /// Apply the requests scripts made: with `owned`, to the window, which
    /// the game has to itself, sending `ctx` the commands (and closing it
    /// after `quit()`); otherwise they're only what scripts are told, the
    /// size the game's `area` until a script sets one.
    pub(crate) fn apply(&mut self, ctx: &egui::Context, area: Rect, owned: bool) {
        if !owned {
            let asked = self.fullscreen_request.is_some() || self.size_request.is_some();
            if asked && !std::mem::replace(&mut self.told, true) {
                LOGGER.info(
                    "set_fullscreen and set_window_size change exported games' windows; \
                     here, scripts are told what they asked for",
                );
            }
            if let Some(on) = self.fullscreen_request.take() {
                self.fullscreen = on;
            }
            if let Some(size) = self.size_request.take() {
                self.size = size;
                self.size_set = true;
            }
            if !self.size_set {
                self.size = area.size();
            }
            self.quit = false;
            return;
        }
        let seen = (
            ctx.input(|input| input.viewport().fullscreen.unwrap_or(false)),
            area.size(),
        );
        // What the window became is what it is
        if self.seen.is_none_or(|(fullscreen, _)| fullscreen != seen.0) {
            self.fullscreen = seen.0;
        }
        if self
            .seen
            .is_none_or(|(_, size)| (size - seen.1).length() > 0.5)
        {
            self.size = seen.1;
        }
        self.seen = Some(seen);
        if let Some(on) = self.fullscreen_request.take() {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(on));
            self.fullscreen = on;
        }
        // A size asked for while fullscreen waits until the window isn't
        if !self.fullscreen
            && let Some(size) = self.size_request.take()
        {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            self.size = size;
        }
        if std::mem::take(&mut self.quit) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

/// A window size scripts asked for, checked like the project's display
/// settings' (whole pixels, rounded).
fn window_size(width: f64, height: f64) -> Result<Vec2, String> {
    let error = || {
        format!(
            "a window is {} to {} pixels wide and high, not {} x {}",
            crate::project::MIN_WINDOW_SIDE,
            crate::project::MAX_WINDOW_SIDE,
            width,
            height
        )
    };
    if !(width.is_finite() && height.is_finite() && width >= 0.0 && height >= 0.0) {
        return Err(error());
    }
    let (width, height) = (width.round(), height.round());
    DisplaySettings::check_window_size((width as u32, height as u32)).map_err(|_| error())?;
    Ok(Vec2::new(width as f32, height as f32))
}

impl LuaScripting {
    pub(crate) fn register_window_bindings(&mut self) -> Result<(), mlua::Error> {
        let globals = self.lua.globals();

        // quit(): end the game: an exported game's window closes, and the
        // editor stops the game (like Reset)
        let window = self.window.clone();
        let quit = self.lua.create_function(move |_, ()| {
            window.borrow_mut().quit = true;
            Ok(())
        })?;
        globals.set("quit", quit)?;

        // set_fullscreen(on): an exported game's window fills the screen,
        // or not, from the next frame
        let window = self.window.clone();
        let set_fullscreen = self.lua.create_function(move |_, on: bool| {
            window.borrow_mut().fullscreen_request = Some(on);
            Ok(())
        })?;
        globals.set("set_fullscreen", set_fullscreen)?;

        // is_fullscreen() -> whether the window fills the screen (or will,
        // as asked)
        let window = self.window.clone();
        let is_fullscreen = self.lua.create_function(move |_, ()| {
            let window = window.borrow();
            Ok(window.fullscreen_request.unwrap_or(window.fullscreen))
        })?;
        globals.set("is_fullscreen", is_fullscreen)?;

        // set_window_size(width, height): the window's size when it isn't
        // fullscreen, in the screen's points
        let window = self.window.clone();
        let set_window_size = self
            .lua
            .create_function(move |_, (width, height): (f64, f64)| {
                let size = window_size(width, height)
                    .map_err(|e| mlua::Error::runtime(format!("set_window_size: {}", e)))?;
                window.borrow_mut().size_request = Some(size);
                Ok(())
            })?;
        globals.set("set_window_size", set_window_size)?;

        // get_window_size() -> width, height: the window's size (or what
        // was asked for)
        let window = self.window.clone();
        let get_window_size = self.lua.create_function(move |_, ()| {
            let window = window.borrow();
            let size = window.size_request.unwrap_or(window.size);
            Ok((size.x, size.y))
        })?;
        globals.set("get_window_size", get_window_size)?;

        // set_cursor(name): the mouse cursor over the game (see CURSORS)
        let window = self.window.clone();
        let set_cursor = self.lua.create_function(move |_, name: String| {
            let Some((_, icon)) = CURSORS.iter().find(|(cursor, _)| *cursor == name) else {
                let names: Vec<&str> = CURSORS.iter().map(|(name, _)| *name).collect();
                return Err(mlua::Error::runtime(format!(
                    "set_cursor: no cursor \"{}\" (there are {})",
                    name,
                    names.join(", ")
                )));
            };
            window.borrow_mut().cursor = *icon;
            Ok(())
        })?;
        globals.set("set_cursor", set_cursor)?;
        Ok(())
    }
}

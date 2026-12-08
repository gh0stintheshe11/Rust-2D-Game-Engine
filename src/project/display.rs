//! How a game's window opens and how it draws images: the project's
//! display settings, in `project.epm`.

use serde::{Deserialize, Serialize};

/// Smallest window side [`DisplaySettings::window_size`] takes, in pixels.
pub const MIN_WINDOW_SIDE: u32 = 64;

/// Largest window side [`DisplaySettings::window_size`] takes, in pixels.
pub const MAX_WINDOW_SIDE: u32 = 8192;

/// A project's display settings, as `"display": {"window_size": [960,
/// 540], "pixel_art": true, …}` in `project.epm`, each left out while it
/// has its default value (the whole object too).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct DisplaySettings {
    /// Width and height the game's window opens at, in pixels; `None`:
    /// the size of the first scene's camera frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_size: Option<(u32, u32)>,
    /// The game opens fullscreen.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fullscreen: bool,
    /// The player can resize the window; the game scales to fit it.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub resizable: bool,
    /// The window's icon: an image of the project, stored relative to the
    /// project with `/` separators, like scene files' paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Images are drawn with nearest filtering instead of smoothed: crisp
    /// pixels at any scale, for pixel art.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pixel_art: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            window_size: None,
            fullscreen: false,
            resizable: true,
            icon: None,
            pixel_art: false,
        }
    }
}

impl DisplaySettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether `size` can be a window's: each side from [`MIN_WINDOW_SIDE`]
    /// to [`MAX_WINDOW_SIDE`] pixels.
    pub fn check_window_size(size: (u32, u32)) -> Result<(), String> {
        let fits = |side: u32| (MIN_WINDOW_SIDE..=MAX_WINDOW_SIDE).contains(&side);
        if fits(size.0) && fits(size.1) {
            Ok(())
        } else {
            Err(format!(
                "a window is {} to {} pixels wide and high, not {} x {}",
                MIN_WINDOW_SIDE, MAX_WINDOW_SIDE, size.0, size.1
            ))
        }
    }
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

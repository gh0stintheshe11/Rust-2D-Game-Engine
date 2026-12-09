//! The stand-in for [`GamepadBackend`] in builds without gamepad support:
//! Linux without the `gamepads` feature (see
//! [`GAMEPADS_BUILT_IN`](super::GAMEPADS_BUILT_IN)).

use super::GamepadEvent;
use crate::logger::LOGGER;

/// Reads no gamepads: this build has no gamepad support.
pub struct GamepadBackend;

impl GamepadBackend {
    /// `None`, saying why in the console.
    pub fn open() -> Option<Self> {
        LOGGER.info(
            "This build reads no gamepads: on Linux they need the gamepads feature \
             (cargo run --features gamepads), whose build needs libudev-dev",
        );
        None
    }

    /// No events.
    pub fn poll(&mut self) -> Vec<GamepadEvent> {
        Vec::new()
    }
}

//! Editor side panels.

/// What's dropped on `response` this frame, if it's a `T`. Unlike
/// `Response::dnd_release_payload`, which takes whatever is dropped and
/// loses it when it isn't a `T`, it leaves another kind of payload for the
/// drop target that takes it.
pub fn dropped<T: std::any::Any + Send + Sync>(
    response: &egui::Response,
) -> Option<std::sync::Arc<T>> {
    response.dnd_hover_payload::<T>()?;
    response.dnd_release_payload::<T>()
}

pub mod animator;
pub mod debugger;
pub mod display_settings;
pub mod files;
pub mod global_scripts;
pub mod hierarchy;
pub mod input_actions;
pub mod inspector;
pub mod timeline;

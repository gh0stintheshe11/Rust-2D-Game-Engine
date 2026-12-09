//! How big an entity is: the size of its physics body, and what it turns
//! around (its middle).

use super::{AttributeValue, Entity};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

thread_local! {
    /// Image sizes read from the files' headers, by path (see
    /// [`forget_image_sizes`]); `None` for files that can't be read.
    static IMAGE_SIZES: RefCell<HashMap<PathBuf, Option<(u32, u32)>>> =
        RefCell::new(HashMap::new());
}

/// An entity's size: its `collider_width` × `collider_height` attributes
/// when it has both, otherwise its first image's size (one frame's, for a
/// sprite sheet) times its `scale` attribute, as drawn. `None` when it has
/// neither, or its image can't be read.
pub fn entity_size(entity: &Entity) -> Option<(f32, f32)> {
    let explicit_width = entity.attribute("collider_width");
    let explicit_height = entity.attribute("collider_height");
    if let (Some(width), Some(height)) = (explicit_width, explicit_height)
        && let (AttributeValue::Float(w), AttributeValue::Float(h)) = (&width.value, &height.value)
    {
        return Some((w.abs(), h.abs()));
    }

    let image = entity.get_image(0).ok()?;
    let (width, height) = match crate::render::atlas::entity_atlas(entity) {
        // An atlas frame: its whole size, untrimmed
        Some(Ok(atlas)) => {
            let [width, height] = atlas.entity_frame(entity).source_size;
            (width as f32, height as f32)
        }
        _ => {
            let image_size = image_size(image)?;
            match crate::render::frame_size(entity) {
                // A sprite sheet: one frame, as the renderer shows it
                Some(frame_size) => crate::render::sheet_frame(image_size, frame_size, 0).1,
                None => (image_size.0 as f32, image_size.1 as f32),
            }
        }
    };
    let (scale_x, scale_y) = entity.get_vector2("scale").unwrap_or((1.0, 1.0));
    Some(((width * scale_x).abs(), (height * scale_y).abs()))
}

/// The size in pixels of the image file at `path`, read from its header the
/// first time it's asked for (bodies are made, and children of turned
/// parents placed, again and again); `None` if it can't be read.
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    if let Some(size) = IMAGE_SIZES.with_borrow(|sizes| sizes.get(path).copied()) {
        return size;
    }
    let size = image::image_dimensions(path).ok();
    IMAGE_SIZES.with_borrow_mut(|sizes| sizes.insert(path.to_path_buf(), size));
    size
}

/// Forget the image sizes read so far, so files changed since are read
/// again. The runtime does it whenever a game starts, as it reloads images.
pub fn forget_image_sizes() {
    IMAGE_SIZES.with_borrow_mut(HashMap::clear);
}

//! Fonts a game brings: the project's `.ttf` and `.otf` files, which
//! scripts draw text in (`draw_text`'s `font` option).

use crate::logger::LOGGER;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What became of a font file asked for.
#[derive(Debug)]
enum Font {
    /// Given to egui as the family `name` in the pass `pass`: egui has it
    /// from then or the next pass
    Given { name: String, pass: u64 },
    /// It can't be read, or isn't a font: the default font draws instead
    Broken,
}

/// The font files of a game, given to egui the first time they're asked
/// for.
#[derive(Debug, Default)]
pub struct GameFonts {
    fonts: HashMap<PathBuf, Font>,
}

impl GameFonts {
    /// The font family to draw text in the font file `path` with: its own
    /// once egui has it. Asked for the first time, the file is read, checked
    /// and given to egui, which has it from the next frame (or at once if no
    /// text was laid out yet in this one): the default font draws until
    /// then, and for good when the file can't be read or isn't a TrueType
    /// or OpenType font (reported once). The family falls back on the
    /// default fonts for characters the font lacks. Call it while egui runs
    /// a frame (`ctx` has fonts then).
    pub fn family(&mut self, ctx: &egui::Context, path: &Path) -> egui::FontFamily {
        let pass = ctx.cumulative_pass_nr();
        let font = match self.fonts.get(path) {
            Some(Font::Given { name, pass: given }) => {
                let family = egui::FontFamily::Name(name.as_str().into());
                if ctx.fonts(|fonts| fonts.definitions().families.contains_key(&family)) {
                    return family;
                }
                if *given == pass {
                    // On its way
                    return egui::FontFamily::Proportional;
                }
                // Lost to another set of fonts since: given again
                give(ctx, path, pass)
            }
            Some(Font::Broken) => return egui::FontFamily::Proportional,
            None => give(ctx, path, pass),
        };
        // Had at once when no text was laid out yet this frame
        let family = match &font {
            Font::Given { name, .. } => {
                let family = egui::FontFamily::Name(name.as_str().into());
                let had = ctx.fonts(|fonts| fonts.definitions().families.contains_key(&family));
                if had {
                    family
                } else {
                    egui::FontFamily::Proportional
                }
            }
            Font::Broken => egui::FontFamily::Proportional,
        };
        self.fonts.insert(path.to_path_buf(), font);
        family
    }

    /// Forget the fonts asked for, so files changed since are read again.
    pub fn clear(&mut self) {
        self.fonts.clear();
    }
}

/// Read a font file and give it to egui as a family of its own, with the
/// default fonts after it.
fn give(ctx: &egui::Context, path: &Path, pass: u64) -> Font {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            LOGGER.warning(format!(
                "Can't read the font {}: {}; the default font draws instead",
                path.display(),
                e
            ));
            return Font::Broken;
        }
    };
    // egui panics on data it can't read as a font: checked first, the way
    // egui reads it
    if skrifa::FontRef::from_index(&bytes, 0).is_err() {
        LOGGER.warning(format!(
            "{} isn't a TrueType or OpenType font; the default font draws instead",
            path.display()
        ));
        return Font::Broken;
    }
    let name = format!("game font {}", path.display());
    let mut definitions = ctx.fonts(|fonts| fonts.definitions().clone());
    definitions
        .font_data
        .insert(name.clone(), Arc::new(egui::FontData::from_owned(bytes)));
    let fallbacks = definitions
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    definitions.families.insert(
        egui::FontFamily::Name(name.as_str().into()),
        std::iter::once(name.clone()).chain(fallbacks).collect(),
    );
    ctx.set_fonts(definitions);
    Font::Given { name, pass }
}

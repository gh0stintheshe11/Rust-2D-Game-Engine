//! The project's display settings (Project > Display Settings…): how the
//! built game's window opens and how it draws images (see
//! `DisplaySettings`). Changes are saved to `project.epm` as they're made;
//! the editor draws images as the game will.

use crate::panels::inspector::project_images;
use crate::state::GuiState;
use rust_2d_game_engine::project::{MAX_WINDOW_SIDE, MIN_WINDOW_SIDE};
use std::path::Path;

/// Window size first offered when the camera frame's can't be had.
const FALLBACK_WINDOW_SIZE: (u32, u32) = (960, 540);

#[derive(Default)]
pub struct DisplaySettingsWindow {
    pub open: bool,
    /// A size being dragged changed the settings: saved when the drag ends
    unsaved: bool,
}

impl DisplaySettingsWindow {
    pub fn show(&mut self, ctx: &egui::Context, gui_state: &mut GuiState) {
        if !self.open {
            return;
        }
        let Some(mut display) = gui_state
            .project_metadata
            .as_ref()
            .map(|metadata| metadata.display.clone())
        else {
            self.open = false;
            return;
        };
        let mut open = true;
        // An edit finished: the settings are saved
        let mut done = false;
        let camera_size = camera_frame_size(gui_state);
        egui::Window::new("Display Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.label(
                    "How the game's window opens and draws once built (Project > Build \
                     Project). The editor draws images as the game will.",
                );
                ui.separator();

                let mut given = display.window_size.is_some();
                ui.horizontal(|ui| {
                    ui.label("Window size");
                    ui.radio_value(&mut given, false, "The camera frame's")
                        .on_hover_text("The first scene's camera width and height, over its zoom");
                    ui.radio_value(&mut given, true, "Given");
                });
                if given != display.window_size.is_some() {
                    display.window_size =
                        given.then(|| camera_size.unwrap_or(FALLBACK_WINDOW_SIZE));
                    done = true;
                }
                if let Some((width, height)) = &mut display.window_size {
                    ui.horizontal(|ui| {
                        let range = MIN_WINDOW_SIDE..=MAX_WINDOW_SIDE;
                        let width = ui.add(
                            egui::DragValue::new(width)
                                .range(range.clone())
                                .suffix(" px"),
                        );
                        ui.label("×");
                        let height =
                            ui.add(egui::DragValue::new(height).range(range).suffix(" px"));
                        for field in [width, height] {
                            // Typed, or a drag let go
                            done |= field.drag_stopped() || (field.changed() && !field.dragged());
                        }
                    });
                }
                done |= ui
                    .checkbox(&mut display.resizable, "Resizable")
                    .on_hover_text("The player can resize the window; the game scales to fit it")
                    .changed();
                done |= ui
                    .checkbox(&mut display.fullscreen, "Fullscreen")
                    .on_hover_text("The game opens fullscreen")
                    .changed();
                ui.horizontal(|ui| {
                    ui.label("Icon");
                    let selected = display.icon.clone().unwrap_or_else(|| "None".to_string());
                    egui::ComboBox::from_id_salt("display_icon")
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(display.icon.is_none(), "None")
                                .clicked()
                            {
                                display.icon = None;
                                done = true;
                            }
                            // The project's images, looked for while the list is open
                            for image in project_images(&gui_state.project_path) {
                                let Some(relative) = relative(&image, &gui_state.project_path)
                                else {
                                    continue;
                                };
                                let chosen = display.icon.as_deref() == Some(relative.as_str());
                                if ui.selectable_label(chosen, &relative).clicked() {
                                    display.icon = Some(relative);
                                    done = true;
                                }
                            }
                        })
                        .response
                        .on_hover_text("The window's icon: one of the project's images");
                });
                done |= ui
                    .checkbox(&mut display.pixel_art, "Pixel art")
                    .on_hover_text("Draw images unsmoothed: crisp pixels at any scale")
                    .changed();
            });
        if !open {
            self.open = false;
        }
        let Some(metadata) = gui_state.project_metadata.as_mut() else {
            return;
        };
        if metadata.display != display {
            metadata.display = display;
            self.unsaved = true;
        }
        if done && std::mem::take(&mut self.unsaved) {
            let _ = gui_state.save_project();
        }
    }
}

/// The size of the active scene's camera frame, in whole pixels within the
/// window sizes allowed.
fn camera_frame_size(gui_state: &GuiState) -> Option<(u32, u32)> {
    let scene = gui_state.scene_manager.as_ref()?.get_active_scene()?;
    let frame = rust_2d_game_engine::render::camera_frame(scene)?;
    let side = |length: f32| (length.round() as u32).clamp(MIN_WINDOW_SIDE, MAX_WINDOW_SIDE);
    Some((side(frame.world_size.0), side(frame.world_size.1)))
}

/// A path under the project, relative to it with `/` separators, as
/// `project.epm` stores paths.
fn relative(path: &Path, project_path: &Path) -> Option<String> {
    let relative = path.strip_prefix(project_path).ok()?;
    let parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(parts.join("/"))
}

use crate::panels::display_settings::DisplaySettingsWindow;
use crate::panels::global_scripts::GlobalScriptsWindow;
use crate::panels::input_actions::InputActionsWindow;
use crate::project::Platform;
use crate::state::GuiState;
use eframe::egui;
use rust_2d_game_engine::logger::LOGGER;
use std::sync::{Arc, Mutex};

pub struct ProjectMenu {
    pub input_actions: InputActionsWindow,
    pub display_settings: DisplaySettingsWindow,
    pub global_scripts: GlobalScriptsWindow,
}

impl ProjectMenu {
    pub fn new() -> Self {
        Self {
            input_actions: InputActionsWindow::default(),
            display_settings: DisplaySettingsWindow::default(),
            global_scripts: GlobalScriptsWindow::default(),
        }
    }

    pub fn show(&mut self, _ctx: &egui::Context, ui: &mut egui::Ui, gui_state: &mut GuiState) {
        if ui
            .add_enabled(gui_state.project_open, egui::Button::new("Input Actions…"))
            .on_hover_text("Named controls such as \"jump\", and the keys and buttons for each")
            .clicked()
        {
            self.input_actions.open = true;
            ui.close();
        }
        if ui
            .add_enabled(
                gui_state.project_open,
                egui::Button::new("Display Settings…"),
            )
            .on_hover_text("The game's window size, fullscreen, icon, and pixel art")
            .clicked()
        {
            self.display_settings.open = true;
            ui.close();
        }
        if ui
            .add_enabled(gui_state.project_open, egui::Button::new("Global Scripts…"))
            .on_hover_text("Scripts that run for the whole game, in every scene: a game manager, a HUD, a pause menu")
            .clicked()
        {
            self.global_scripts.open = true;
            ui.close();
        }
        let enabled = gui_state.project_open && !*gui_state.is_building.lock().unwrap();
        ui.add_enabled_ui(enabled, |ui| {
            ui.menu_button("Export Game", |ui| {
                for platform in Platform::ALL {
                    // This computer's player can be built from a checkout
                    let available = crate::project::find_player(platform).is_some()
                        || (Some(platform) == Platform::current()
                            && crate::project::export::engine_checkout().is_some());
                    let response = ui
                        .add_enabled(available, egui::Button::new(platform.label()))
                        .on_hover_text(format!(
                            "The game for {}, in export/{}: the engine's player with the \
                             project's data, nothing to compile",
                            platform.label(),
                            platform.name()
                        ))
                        .on_disabled_hover_text(format!(
                            "Put {} from the engine's release next to the editor",
                            platform.player_file()
                        ));
                    if response.clicked() {
                        // The shell saves the script editor buffer, then
                        // calls start_export
                        gui_state.export_requested = Some(platform);
                        ui.close();
                    }
                }
            });
        });
        if ui
            .add_enabled(gui_state.project_open, egui::Button::new("Clear Save Data"))
            .on_hover_text(
                "Delete what the game saved with save_data while playing in the editor \
                 (saves/save.json)",
            )
            .clicked()
        {
            gui_state.clear_save_data_requested = true;
            ui.close();
        }
    }

    pub fn show_active_popup(&mut self, ctx: &egui::Context, gui_state: &mut GuiState) {
        self.input_actions.show(ctx, gui_state);
        self.display_settings.show(ctx, gui_state);
        self.global_scripts.show(ctx, gui_state);
        if gui_state.show_build_project_popup {
            Self::render_build_project_popup(ctx, gui_state);
        }
    }

    fn render_build_project_popup(ctx: &egui::Context, gui_state: &mut GuiState) {
        let is_building = *gui_state.is_building.lock().unwrap();
        let result = gui_state.build_result.lock().unwrap().clone();

        // A modal blocks the rest of the editor while it is open
        egui::Modal::new(egui::Id::unique("build_project_modal")).show(ctx, |ui| {
            ui.set_min_width(260.0);
            ui.vertical_centered(|ui| {
                ui.heading("Export Game");
                ui.add_space(8.0);
                if is_building {
                    ui.label("Exporting…");
                    ui.add(egui::Spinner::new());
                } else {
                    match &result {
                        Some(Ok(folder)) => ui.label(format!("Exported to {}", folder.display())),
                        Some(Err(err)) => ui.colored_label(egui::Color32::RED, err),
                        None => {
                            ui.colored_label(egui::Color32::RED, "The export stopped unexpectedly.")
                        }
                    };
                    ui.add_space(8.0);
                    if ui.button("OK").clicked() {
                        *gui_state.build_result.lock().unwrap() = None;
                        gui_state.show_build_project_popup = false;
                    }
                }
            });
        });
        if is_building {
            ctx.request_repaint();
        }
    }
}

/// Export the open project for `platform` on a background thread (building
/// the player first when the editor runs from an engine checkout without
/// one) and show the progress popup. Call after saving everything the game
/// should include.
pub fn start_export(gui_state: &mut GuiState, platform: Platform) {
    let project_path = gui_state.project_path.clone();
    let title = gui_state.project_metadata.as_ref().map_or_else(
        || gui_state.project_name.clone(),
        |m| m.project_name.clone(),
    );
    let build_result = Arc::clone(&gui_state.build_result);
    let is_building = Arc::clone(&gui_state.is_building);
    *is_building.lock().unwrap() = true;
    gui_state.show_build_project_popup = true;
    LOGGER.info(format!("Exporting '{}' for {}", title, platform.label()));

    std::thread::spawn(move || {
        // Clears the flag even if the export panics, so the popup can close
        let _building = BuildingFlag(Arc::clone(&is_building));
        let player = match crate::project::find_player(platform) {
            Some(player) => Ok(player),
            None => crate::project::build_player(),
        };
        let folder = crate::project::export_folder(&project_path, platform, &title);
        let result = player.and_then(|player| {
            crate::project::export_game(&project_path, &title, &player, platform, &folder)
                .map(|()| folder)
        });
        match &result {
            Ok(folder) => LOGGER.info(format!("Exported the game to {}", folder.display())),
            Err(err) => LOGGER.error(format!("Export failed: {}", err)),
        }
        *build_result.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
    });
}

/// Resets the "building" flag when dropped.
struct BuildingFlag(Arc<Mutex<bool>>);

impl Drop for BuildingFlag {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = false;
    }
}

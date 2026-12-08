use crate::panels::hierarchy::SceneHierarchy;
use crate::panels::hierarchy::popup::RenameTarget;
use crate::state::{GuiState, ScenePanelSelectedItem};
use egui::{Context, Ui};
use uuid::Uuid;

/// Lightweight per-frame view of an entity for the hierarchy tree.
/// Only names are copied - never the attribute map.
pub struct EntityDisplay {
    pub id: Uuid,
    pub name: String,
    pub image_names: Vec<String>,
    pub sound_names: Vec<String>,
    /// Each script's file name and path
    pub scripts: Vec<(String, std::path::PathBuf)>,
    /// Visible and active: drawn in the game (hidden ones show faded)
    pub shown: bool,
}

pub struct EntityItem;

impl EntityItem {
    pub fn show_entities(
        ui: &mut Ui,
        ctx: &Context,
        hierarchy: &mut SceneHierarchy,
        gui_state: &mut GuiState,
        scene_id: &Uuid,
        entities: &[EntityDisplay],
    ) {
        for entity in entities {
            if !hierarchy.search_query.is_empty()
                && !entity
                    .name
                    .to_lowercase()
                    .contains(&hierarchy.search_query.to_lowercase())
            {
                continue;
            }

            let header_id = ui.make_persistent_id(entity.id);

            // Show as collapsable if it has any attached assets
            let has_assets = !entity.image_names.is_empty()
                || !entity.sound_names.is_empty()
                || !entity.scripts.is_empty();

            if has_assets {
                egui::collapsing_header::CollapsingState::load_with_default_open(
                    ctx, header_id, true,
                )
                .show_header(ui, |ui| {
                    EntityItem::tree_item_entity(ui, scene_id, entity, hierarchy, gui_state);
                })
                .body(|ui| {
                    for filename in &entity.image_names {
                        ui.horizontal(|ui| {
                            ui.label(format!("🔆 {}", filename));
                        });
                    }
                    for filename in &entity.sound_names {
                        ui.horizontal(|ui| {
                            ui.label(format!("🎵 {}", filename));
                        });
                    }
                    for (filename, path) in &entity.scripts {
                        ui.horizontal(|ui| {
                            // Clicking a script opens it in the code editor
                            if ui
                                .selectable_label(false, format!("📄 {}", filename))
                                .on_hover_text("Open in the script editor")
                                .clicked()
                            {
                                gui_state.open_script_request = Some(path.clone());
                            }
                        });
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    EntityItem::tree_item_entity(ui, scene_id, entity, hierarchy, gui_state);
                });
            }
        }
    }

    pub fn tree_item_entity(
        ui: &mut Ui,
        scene_id: &Uuid,
        entity: &EntityDisplay,
        hierarchy: &mut SceneHierarchy,
        gui_state: &mut GuiState,
    ) {
        let (entity_id, entity_name) = (&entity.id, entity.name.as_str());
        let selected = matches!(
            gui_state.scene_panel_selected_item,
            ScenePanelSelectedItem::Entity(s_id, e_id) if s_id == *scene_id && e_id == *entity_id
        );

        // Just show the filename without path
        let display_name = if let Some(name) = entity_name.split('/').next_back() {
            name
        } else {
            entity_name
        };

        let mut label = egui::RichText::new(format!("🖼 {}", display_name));
        if !entity.shown {
            label = label.weak();
        }
        let mut response = ui.selectable_label(selected, label);
        if !entity.shown {
            response = response.on_hover_text("Hidden or inactive: not drawn in the game");
        }
        if response.clicked() {
            gui_state.select_entity(*scene_id, *entity_id);
        }

        response.context_menu(|ui| {
            if ui.button("Attach Asset").clicked() {
                hierarchy.popup_manager.resource_selection = Some((*scene_id, *entity_id));
                hierarchy.popup_manager.resource_selection_popup_active = true;
                ui.close();
            }
            if ui.button("Detach Asset").clicked() {
                hierarchy.popup_manager.manage_assets_entity = Some((*scene_id, *entity_id));
                hierarchy.popup_manager.manage_assets_popup_active = true;
                ui.close();
            }
            if ui.button("Rename").clicked() {
                hierarchy.popup_manager.start_rename(
                    RenameTarget::Entity(*scene_id, *entity_id),
                    entity_name.to_string(),
                );
                ui.close();
            }
            let duplicate_shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::D,
            ));
            if ui
                .add(egui::Button::new("Duplicate").shortcut_text(duplicate_shortcut))
                .clicked()
            {
                gui_state.duplicate_entity(*scene_id, *entity_id);
                ui.close();
            }
            let copy_shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::C,
            ));
            if ui
                .add(egui::Button::new("Copy").shortcut_text(copy_shortcut))
                .on_hover_text("Paste it into a scene with Ctrl+V or the scene's menu")
                .clicked()
            {
                if let Some(text) = gui_state.copy_entity(*scene_id, *entity_id) {
                    ui.ctx().copy_text(text);
                }
                ui.close();
            }
            if ui.button("Delete").clicked() {
                hierarchy.popup_manager.pending_delete =
                    Some(crate::panels::hierarchy::popup::PendingDelete::Entity(
                        *scene_id,
                        *entity_id,
                        entity_name.to_string(),
                    ));
                ui.close();
            }
        });
    }
}

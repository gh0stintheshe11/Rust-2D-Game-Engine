use crate::panels::files::DraggedAsset;
use crate::panels::hierarchy::SceneHierarchy;
use crate::panels::hierarchy::popup::RenameTarget;
use crate::state::GuiState;
use egui::{Context, Ui};
use std::collections::{HashMap, HashSet};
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
    /// The entity it's under, if any
    pub parent: Option<Uuid>,
    /// The root of an instance of a template (marked 🔗)
    pub instance: bool,
}

/// Entities dragged in the tree, the one dragged or, when it's selected,
/// the selected ones: dropped on another entity of their scene, they go
/// under it; dropped on their scene, they become top-level.
#[derive(Clone, Debug)]
pub struct DraggedEntity {
    pub scene_id: Uuid,
    pub entity_ids: Vec<Uuid>,
}

/// Outline a drop target while an entity or an asset is held over it.
pub fn highlight_drop_target(ui: &Ui, response: &egui::Response) {
    if response.dnd_hover_payload::<DraggedEntity>().is_some()
        || response.dnd_hover_payload::<DraggedAsset>().is_some()
    {
        ui.painter().rect_stroke(
            response.rect,
            2.0,
            egui::Stroke::new(1.5, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Outside,
        );
    }
}

pub struct EntityItem;

impl EntityItem {
    /// A scene's entities: a tree of children under their parents, or,
    /// while searching, a flat list of the entities found.
    pub fn show_entities(
        ui: &mut Ui,
        ctx: &Context,
        hierarchy: &mut SceneHierarchy,
        gui_state: &mut GuiState,
        scene_id: &Uuid,
        entities: &[EntityDisplay],
    ) {
        let query = hierarchy.search_query.to_lowercase();
        if !query.is_empty() {
            for entity in entities {
                if entity.name.to_lowercase().contains(&query) {
                    Self::show_entity(
                        ui,
                        ctx,
                        hierarchy,
                        gui_state,
                        scene_id,
                        entity,
                        &HashMap::new(),
                    );
                }
            }
            return;
        }
        let ids: HashSet<Uuid> = entities.iter().map(|entity| entity.id).collect();
        let mut children: HashMap<Uuid, Vec<&EntityDisplay>> = HashMap::new();
        let mut roots = Vec::new();
        for entity in entities {
            match entity.parent.filter(|parent| ids.contains(parent)) {
                Some(parent) => children.entry(parent).or_default().push(entity),
                None => roots.push(entity),
            }
        }
        // Entities no top-level one leads to (a loop of parents) are shown
        // top-level, never lost
        let mut reached: HashSet<Uuid> = HashSet::new();
        let mut stack: Vec<Uuid> = roots.iter().map(|entity| entity.id).collect();
        while let Some(id) = stack.pop() {
            if reached.insert(id)
                && let Some(list) = children.get(&id)
            {
                stack.extend(list.iter().map(|child| child.id));
            }
        }
        roots.extend(
            entities
                .iter()
                .filter(|entity| !reached.contains(&entity.id)),
        );
        for entity in roots {
            Self::show_entity(ui, ctx, hierarchy, gui_state, scene_id, entity, &children);
        }
    }

    /// An entity's row, and under it (collapsible) its assets and its
    /// children's rows.
    fn show_entity(
        ui: &mut Ui,
        ctx: &Context,
        hierarchy: &mut SceneHierarchy,
        gui_state: &mut GuiState,
        scene_id: &Uuid,
        entity: &EntityDisplay,
        children: &HashMap<Uuid, Vec<&EntityDisplay>>,
    ) {
        let kids = children.get(&entity.id).map_or(&[][..], Vec::as_slice);
        let has_assets = !entity.image_names.is_empty()
            || !entity.sound_names.is_empty()
            || !entity.scripts.is_empty();
        if !has_assets && kids.is_empty() {
            ui.horizontal(|ui| {
                EntityItem::tree_item_entity(ui, scene_id, entity, hierarchy, gui_state);
            });
            return;
        }
        let header_id = ui.make_persistent_id(entity.id);
        egui::collapsing_header::CollapsingState::load_with_default_open(ctx, header_id, true)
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
                for child in kids {
                    Self::show_entity(ui, ctx, hierarchy, gui_state, scene_id, child, children);
                }
            });
    }

    pub fn tree_item_entity(
        ui: &mut Ui,
        scene_id: &Uuid,
        entity: &EntityDisplay,
        hierarchy: &mut SceneHierarchy,
        gui_state: &mut GuiState,
    ) {
        let (entity_id, entity_name) = (&entity.id, entity.name.as_str());
        let selected = gui_state.is_selected(*scene_id, *entity_id);

        // Just show the filename without path
        let display_name = if let Some(name) = entity_name.split('/').next_back() {
            name
        } else {
            entity_name
        };

        let link = if entity.instance { "🔗 " } else { "" };
        let mut label = egui::RichText::new(format!("🖼 {}{}", link, display_name));
        if !entity.shown {
            label = label.weak();
        }
        // Dragged onto another entity, it goes under it
        let mut response = ui
            .selectable_label(selected, label)
            .interact(egui::Sense::drag());
        if response.drag_started() {
            let entity_ids = match gui_state.selection_roots() {
                Some((_, roots)) if selected => roots,
                _ => vec![*entity_id],
            };
            response.dnd_set_drag_payload(DraggedEntity {
                scene_id: *scene_id,
                entity_ids,
            });
        }
        highlight_drop_target(ui, &response);
        if let Some(dragged) = crate::panels::dropped::<DraggedEntity>(&response)
            && dragged.scene_id == *scene_id
        {
            gui_state.reparent_entities(*scene_id, &dragged.entity_ids, Some(*entity_id));
        }
        // An asset from the files panel is attached to it
        if let Some(asset) = crate::panels::dropped::<DraggedAsset>(&response) {
            gui_state.attach_asset(*scene_id, *entity_id, &asset.0);
        }
        if !entity.shown {
            response = response.on_hover_text("Hidden or inactive: not drawn in the game");
        }
        if response.clicked() {
            // Ctrl (Cmd) adds it to the selection, or takes it out
            if ui.input(|i| i.modifiers.command) {
                gui_state.toggle_entity(*scene_id, *entity_id);
            } else {
                gui_state.select_entity(*scene_id, *entity_id);
            }
        }

        response.context_menu(|ui| {
            if ui
                .button("Add Child Entity…")
                .on_hover_text("A new entity under this one, where it is")
                .clicked()
            {
                gui_state.select_entity(*scene_id, *entity_id);
                hierarchy.popup_manager.start_create_child(*entity_id);
                ui.close();
            }
            if entity.parent.is_some()
                && ui
                    .button("Make Top-Level")
                    .on_hover_text("Take it out from under its parent, where it is")
                    .clicked()
            {
                gui_state.reparent_entity(*scene_id, *entity_id, None);
                ui.close();
            }
            ui.separator();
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
                // The selection, when it's part of it
                if selected {
                    gui_state.duplicate_selection();
                } else {
                    gui_state.duplicate_entity(*scene_id, *entity_id);
                }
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
                let text = if selected {
                    gui_state.copy_selection()
                } else {
                    gui_state.copy_entity(*scene_id, *entity_id)
                };
                if let Some(text) = text {
                    ui.ctx().copy_text(text);
                }
                ui.close();
            }
            if ui.button("Delete").clicked() {
                use crate::panels::hierarchy::popup::PendingDelete;
                // The selection, when it's part of it
                hierarchy.popup_manager.pending_delete = if selected {
                    PendingDelete::of_selection(gui_state)
                } else {
                    Some(PendingDelete::Entity(
                        *scene_id,
                        *entity_id,
                        entity_name.to_string(),
                    ))
                };
                ui.close();
            }
        });
    }
}

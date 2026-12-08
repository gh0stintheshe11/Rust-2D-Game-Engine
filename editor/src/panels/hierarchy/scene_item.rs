use crate::panels::files::DraggedAsset;
use crate::panels::hierarchy::popup::RenameTarget;
use crate::panels::hierarchy::{
    SceneHierarchy,
    entity_item::{DraggedEntity, EntityDisplay, EntityItem, highlight_drop_target},
};
use crate::state::{GuiState, ScenePanelSelectedItem};
use egui::{Context, Ui};
use uuid::Uuid;

/// Lightweight per-frame view of a scene for the hierarchy tree.
struct SceneDisplay {
    id: Uuid,
    name: String,
    entities: Vec<EntityDisplay>,
}

pub struct SceneItem;

impl SceneItem {
    pub fn show_scenes(
        ui: &mut Ui,
        ctx: &Context,
        hierarchy: &mut SceneHierarchy,
        gui_state: &mut GuiState,
    ) {
        // Build a cheap display model (ids + names only) so the tree can
        // render while handlers freely mutate gui_state.scene_manager.
        // Cloning attribute maps every frame is what we're avoiding here.
        let mut scenes: Vec<SceneDisplay> = if let Some(scene_manager) = &gui_state.scene_manager {
            scene_manager
                .scenes
                .iter()
                .map(|(scene_id, scene)| {
                    let file_name = |path: &std::path::Path| {
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    };
                    let mut entities: Vec<EntityDisplay> = scene
                        .entities
                        .iter()
                        .map(|(entity_id, entity)| EntityDisplay {
                            id: *entity_id,
                            name: entity.name.clone(),
                            image_names: entity.images.iter().map(|p| file_name(p)).collect(),
                            sound_names: entity.sounds.iter().map(|p| file_name(p)).collect(),
                            scripts: entity
                                .scripts
                                .iter()
                                .map(|path| (file_name(path), path.clone()))
                                .collect(),
                            shown: scene.is_visible(entity),
                            parent: entity.parent,
                            instance: entity.prefab.as_deref().is_some_and(|link| link.root),
                        })
                        .collect();
                    entities.sort_by_key(|e| e.name.to_lowercase());

                    SceneDisplay {
                        id: *scene_id,
                        name: scene.name.clone(),
                        entities,
                    }
                })
                .collect()
        } else {
            egui::Frame {
                inner_margin: egui::Margin {
                    left: 4,
                    right: 0,
                    top: 0,
                    bottom: 0,
                },
                outer_margin: egui::Margin::ZERO,
                corner_radius: egui::CornerRadius::ZERO,
                shadow: eframe::epaint::Shadow::NONE,
                fill: egui::Color32::TRANSPARENT,
                stroke: egui::Stroke::NONE,
            }
            .show(ui, |ui| {
                ui.label("No scenes loaded.");
            });
            return;
        };

        scenes.sort_by_key(|s| s.name.to_lowercase());

        for scene in &scenes {
            let header_id = ui.make_persistent_id(scene.id);
            egui::collapsing_header::CollapsingState::load_with_default_open(ctx, header_id, true)
                .show_header(ui, |ui| {
                    SceneItem::tree_item_scene(ui, &scene.id, &scene.name, hierarchy, gui_state);
                })
                .body(|ui| {
                    EntityItem::show_entities(
                        ui,
                        ctx,
                        hierarchy,
                        gui_state,
                        &scene.id,
                        &scene.entities,
                    );
                });
        }
    }

    fn tree_item_scene(
        ui: &mut Ui,
        scene_id: &Uuid,
        scene_name: &str,
        hierarchy: &mut SceneHierarchy,
        gui_state: &mut GuiState,
    ) {
        ui.horizontal(|ui| {
            let selected = matches!(
                gui_state.scene_panel_selected_item,
                ScenePanelSelectedItem::Scene(s_id) if s_id == *scene_id
            );

            let is_active = gui_state
                .scene_manager
                .as_ref()
                .is_some_and(|manager| manager.active_scene == Some(*scene_id));
            let label = if is_active {
                format!("{} (active)", scene_name)
            } else {
                scene_name.to_string()
            };
            let response = ui.selectable_label(selected, label);
            if response.clicked() {
                gui_state.select_scene(*scene_id);
            }
            // An entity of the scene dropped here becomes top-level
            highlight_drop_target(ui, &response);
            if let Some(dragged) = crate::panels::dropped::<DraggedEntity>(&response)
                && dragged.scene_id == *scene_id
            {
                gui_state.reparent_entities(*scene_id, &dragged.entity_ids, None);
            }
            // An image from the files panel becomes a sprite in the middle
            // of the scene's camera frame
            if let Some(asset) = crate::panels::dropped::<DraggedAsset>(&response) {
                add_sprite_in_view(gui_state, *scene_id, &asset.0);
            }

            response.context_menu(|ui| {
                if ui.button("Rename").clicked() {
                    hierarchy
                        .popup_manager
                        .start_rename(RenameTarget::Scene(*scene_id), scene_name.to_string());
                    ui.close();
                }
                if ui.button("Delete").clicked() {
                    hierarchy.popup_manager.pending_delete =
                        Some(crate::panels::hierarchy::popup::PendingDelete::Scene(
                            *scene_id,
                            scene_name.to_string(),
                        ));
                    ui.close();
                }
                let paste_shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::V,
                ));
                if ui
                    .add_enabled(
                        gui_state.copied_entity.is_some(),
                        egui::Button::new("Paste Entity").shortcut_text(paste_shortcut),
                    )
                    .on_disabled_hover_text("Copy an entity first (its menu, or Ctrl+C)")
                    .clicked()
                {
                    gui_state.paste_copied_entity(*scene_id);
                    ui.close();
                }
                if ui
                    .add_enabled(
                        !gui_state.copied_templates.is_empty(),
                        egui::Button::new("Paste as Instance"),
                    )
                    .on_hover_text(
                        "A copy that follows the entity copied (its template): change the \
                         template, and its instances change too, but for what you change on \
                         an instance",
                    )
                    .on_disabled_hover_text("Copy an entity first (its menu, or Ctrl+C)")
                    .clicked()
                {
                    gui_state.paste_instances(*scene_id);
                    ui.close();
                }
                if ui
                    .add_enabled(!is_active, egui::Button::new("Set Active"))
                    .on_hover_text("The scene that plays and that exported games start in")
                    .clicked()
                {
                    let activated = gui_state
                        .scene_manager
                        .as_mut()
                        .is_some_and(|manager| manager.set_active_scene(*scene_id).is_ok());
                    if activated {
                        gui_state.commit_change();
                    }
                    ui.close();
                }
            });
        });
    }
}

/// A new sprite showing an image dropped on a scene, in the middle of the
/// scene's camera frame; anything else dropped there is reported.
fn add_sprite_in_view(gui_state: &mut GuiState, scene_id: Uuid, path: &std::path::Path) {
    if crate::project::AssetType::of(path) != Some(crate::project::AssetType::Image) {
        rust_2d_game_engine::logger::LOGGER.warning(
            "Only images become entities when dropped on a scene: drop sounds and scripts on an entity",
        );
        return;
    }
    let center = gui_state
        .scene_manager
        .as_ref()
        .and_then(|manager| manager.get_scene(scene_id))
        .and_then(rust_2d_game_engine::render::camera_frame)
        .map_or((0.0, 0.0), |frame| {
            (
                frame.world_min.0 + frame.world_size.0 / 2.0,
                frame.world_min.1 + frame.world_size.1 / 2.0,
            )
        });
    let size = rust_2d_game_engine::scene::image_size(path)
        .map_or((0.0, 0.0), |(w, h)| (w as f32, h as f32));
    gui_state.add_sprite(
        scene_id,
        path,
        (center.0 - size.0 / 2.0, center.1 - size.1 / 2.0),
    );
}

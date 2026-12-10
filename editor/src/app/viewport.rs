//! The scene viewport: editing view, play mode, and play controls.

use super::EditorApp;
use super::gizmos::{self, Gizmo, Handle, ViewportDrag};
use crate::panels::files::DraggedAsset;
use crate::project::AssetType;
use crate::state::TileTool;
use eframe::egui;
use rust_2d_game_engine::logger::LOGGER;
use rust_2d_game_engine::runtime::{CameraMode, RuntimeState};

impl EditorApp {
    /// The center area: the script editor, or the scene viewport with the
    /// play controls.
    pub(super) fn show_center_panel(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let content_rect = ui.available_rect_before_wrap();

        // First fill the background
        if self.show_editor {
            self.show_script_editor(ui, content_rect);
        } else {
            // Render only the viewport content when play in the GUI.
            // Paused/Ended still route to the runtime so the freeze
            // frame of the running game stays visible.
            let runtime_state = self.game_runtime.get_state();
            if matches!(
                runtime_state,
                RuntimeState::Playing | RuntimeState::Paused | RuntimeState::Ended
            ) {
                // The game is shown through the editor's camera
                let camera = self.render_engine.camera;
                self.game_runtime.set_camera_mode(CameraMode::Free {
                    position: camera.position,
                    zoom: camera.zoom,
                });
                self.game_runtime
                    .set_show_colliders(self.gui_state.show_colliders);

                let game_view_rect = ui.available_rect_before_wrap();
                self.game_runtime.update(ctx, ui, game_view_rect);

                // Then draw the game camera bounds, from the game's own
                // scenes: scripts may move the camera or switch scenes
                let camera_lines = self
                    .game_runtime
                    .get_scene_manager()
                    .get_active_scene()
                    .map(|scene| self.render_engine.get_game_camera_bounds(scene));
                if let Some(camera_lines) = camera_lines {
                    for (start, end) in camera_lines {
                        ui.painter().line_segment(
                            [
                                egui::pos2(
                                    content_rect.min.x + start.0,
                                    content_rect.min.y + start.1,
                                ),
                                egui::pos2(content_rect.min.x + end.0, content_rect.min.y + end.1),
                            ],
                            egui::Stroke::new(2.0_f32, egui::Color32::RED),
                        );
                    }
                }
            } else {
                // Render the game view first
                self.render_scene(ui);
            }

            // Get viewport rect for input handling
            let viewport_rect = ui.max_rect();

            // Game control buttons floating on top
            ui.with_layout(
                egui::Layout::top_down_justified(egui::Align::Center),
                |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_space((ui.available_width() - 170.0) * 0.5);

                        // Check if a project is loaded
                        if !self.gui_state.project_open {
                            // No project loaded - show disabled buttons or message
                            ui.add_enabled(false, egui::Button::new("▶ Play"));
                            ui.add_enabled(false, egui::Button::new("⏸ Pause"));
                            ui.add_enabled(false, egui::Button::new("⏹ Reset"));
                            return;
                        }

                        // Project is loaded - show normal controls
                        match self.game_runtime.get_state() {
                            RuntimeState::Stopped => {
                                if ui.button("▶ Play").clicked() {
                                    // Scripts are (re)loaded from disk on play
                                    if !self.save_editor_if_dirty() {
                                        LOGGER
                                            .warning("Playing without the unsaved script changes");
                                    }
                                    // Sync scene manager before starting
                                    self.sync_scene_manager_to_runtime();

                                    match self.game_runtime.run() {
                                        Ok(_) => {
                                            LOGGER.info("Game started successfully");
                                        }
                                        Err(error) => {
                                            LOGGER
                                                .error(format!("Failed to start game: {}", error));
                                        }
                                    }
                                }
                            }
                            RuntimeState::Playing => {
                                if ui.button("⏸ Pause").clicked() {
                                    self.game_runtime.pause();
                                }
                            }
                            RuntimeState::Paused => {
                                if ui.button("▶ Resume").clicked() {
                                    self.game_runtime.resume();
                                }
                            }
                            RuntimeState::Ended => {
                                // Game over: only Reset makes sense
                                ui.add_enabled(
                                    false,
                                    egui::Button::new("⏹ Game Over"),
                                )
                                .on_disabled_hover_text(
                                    "A script ended the game. Press Reset to restore the scene.",
                                );
                            }
                        }

                        if ui.button("⏹ Reset").clicked() {
                            self.game_runtime.reset();
                        }
                    });
                },
            );

            // Camera reset button in bottom right
            ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                ui.add_space(4.0); // Bottom margin
                ui.horizontal(|ui| {
                    ui.add_space(2.0); // Right margin
                    let button = ui.add_sized(
                        [20.0, 20.0], // Fixed size of 24x24 pixels
                        egui::Button::new("🔄"),
                    );
                    if button.clicked() {
                        self.render_engine.camera.reset();
                    }
                    button.on_hover_text("Reset Camera"); // Tooltip text
                });
            });

            // While playing, the runtime reads input itself (in
            // `update`); otherwise it drives the editor camera
            if self.game_runtime.get_state() != RuntimeState::Playing {
                ctx.input(|input| self.input_handler.handle_input(input));
            }

            // Then handle editor viewport controls only when not playing, and
            // only when the pointer is over the viewport itself (not over a
            // window or popup floating above it)
            if self.game_runtime.get_state() != RuntimeState::Playing
                && ui.rect_contains_pointer(viewport_rect)
                && let Some(cursor_pos) = ui.ctx().input(|i| i.pointer.hover_pos())
            {
                // Editor camera controls
                if self
                    .input_handler
                    .is_mouse_button_pressed(egui::PointerButton::Secondary)
                    || (self
                        .input_handler
                        .is_mouse_button_pressed(egui::PointerButton::Primary)
                        && ui.ctx().input(|i| i.modifiers.alt))
                {
                    ui.ctx().input(|i| {
                        let delta = i.pointer.delta();
                        // Convert screen-space delta to world units
                        let zoom = self.render_engine.camera.zoom.max(0.0001);
                        self.render_engine
                            .camera
                            .move_by(-delta.x / zoom, -delta.y / zoom);
                    });
                }

                // Editor zoom control: zoom towards the cursor, proportionally
                // to the scroll amount (so speed doesn't depend on the frame
                // rate); horizontal scrolling doesn't zoom
                if let Some(scroll_delta) = self.input_handler.get_scroll_delta()
                    && scroll_delta.y != 0.0
                {
                    let zoom_factor = (scroll_delta.y * 0.002).exp();

                    let camera = &mut self.render_engine.camera;
                    let old_zoom = camera.zoom.max(0.0001);
                    let local = cursor_pos - viewport_rect.min;
                    // World point under the cursor before zooming
                    let world_x = local.x / old_zoom + camera.position.0;
                    let world_y = local.y / old_zoom + camera.position.1;

                    camera.zoom_by(zoom_factor);

                    // Keep that world point under the cursor
                    let new_zoom = camera.zoom.max(0.0001);
                    camera.position.0 = world_x - local.x / new_zoom;
                    camera.position.1 = world_y - local.y / new_zoom;
                }
            }

            // Debug overlay in the bottom-left of the game view
            if self.gui_state.show_debug_overlay {
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(38.0); // Bottom margin
                    ui.horizontal(|ui| {
                        ui.add_space(4.0); // Left margin
                        ui.vertical(|ui| {
                            let white = egui::Color32::WHITE;

                            // Cursor position
                            if let Some(cursor_pos) = ui.ctx().input(|i| i.pointer.hover_pos()) {
                                ui.colored_label(
                                    white,
                                    format!("Cursor: ({:.1}, {:.1})", cursor_pos.x, cursor_pos.y),
                                );
                            } else {
                                ui.colored_label(white, "Cursor: Outside");
                            }

                            // Active inputs
                            let all_inputs = self.input_handler.get_all_active_inputs();
                            let keys_str = if all_inputs.is_empty() {
                                "None".to_string()
                            } else {
                                all_inputs.join(", ")
                            };
                            ui.colored_label(white, format!("Keys: {}", keys_str));

                            // Viewport size
                            ui.colored_label(
                                white,
                                format!(
                                    "Viewport: {:.0}x{:.0}",
                                    viewport_rect.width(),
                                    viewport_rect.height()
                                ),
                            );
                        });
                    });
                });
            }
        }
    }

    fn render_scene(&mut self, ui: &mut egui::Ui) {
        let content_rect = ui.available_rect_before_wrap();

        // Update render engine with the full viewport dimensions first
        self.render_engine
            .update_viewport_size(content_rect.width(), content_rect.height());
        self.render_engine.set_grid_size(self.gui_state.grid_size);

        // Draw grid and game content using the full viewport area
        let grid_lines = self.render_engine.get_grid_lines();
        for (start, end) in grid_lines {
            ui.painter().line_segment(
                [
                    egui::pos2(content_rect.min.x + start.0, content_rect.min.y + start.1),
                    egui::pos2(content_rect.min.x + end.0, content_rect.min.y + end.1),
                ],
                egui::Stroke::new(0.5_f32, egui::Color32::from_gray(60)),
            );
        }

        // Render game content
        let Some(scene_manager) = &self.gui_state.scene_manager else {
            return;
        };
        let Some(active_scene_id) = scene_manager.active_scene else {
            return;
        };
        let Some(active_scene) = scene_manager.get_scene(active_scene_id) else {
            return;
        };
        // With the Animation window open, the selected entity shows its
        // clip at the playhead (on a copy: the scene keeps its values)
        let posed;
        let active_scene = match self.timeline.preview(&self.gui_state) {
            Some((entity, clip, time)) if active_scene.entities.contains_key(&entity) => {
                let mut scene = active_scene.clone();
                rust_2d_game_engine::animation::pose(&mut scene, entity, clip, time);
                posed = scene;
                &posed
            }
            _ => active_scene,
        };
        // The selected emitter previews its particles; others' fade away
        let selected = match self.gui_state.selected_item {
            crate::state::SelectedItem::Entity(_, entity_id) => Some(entity_id),
            _ => None,
        };
        let dt = ui.input(|i| i.stable_dt).min(MAX_PREVIEW_DT);
        self.render_engine.update_particles(
            active_scene,
            dt,
            |id| Some(id) == selected,
            Vec::new(),
        );
        if self.render_engine.particle_count() > 0 {
            ui.ctx().request_repaint();
        }
        // ...and the selected tilemap its animated tiles
        let animated_tiles = selected
            .and_then(|id| active_scene.get_entity(id).ok())
            .and_then(|entity| entity.tilemap.as_ref())
            .is_some_and(|tilemap| tilemap.has_animations());
        if animated_tiles {
            self.render_engine.advance_tile_animations(dt);
            ui.ctx().request_repaint();
        } else {
            self.render_engine.reset_tile_animations();
        }
        let render_queue = self.render_engine.render(active_scene);

        // Lights, blend modes, shaders and post-processing as the game
        // shows them (on the GPU renderer)
        let effects = self
            .render_engine
            .scene_effects(active_scene, &render_queue);
        let zoom = self.render_engine.camera.zoom;
        let frame_scale = rust_2d_game_engine::render::camera_frame(active_scene)
            .map_or(zoom, |frame| {
                zoom * frame.world_size.0 / frame.size.0.max(f32::MIN_POSITIVE)
            });
        let time = ui.input(|i| i.time) as f32;
        self.render_engine.paint_scene(
            ui.painter(),
            &rust_2d_game_engine::render::SceneDraw {
                queue: &render_queue,
                origin: content_rect.min,
                clip: content_rect,
                effects: &effects,
                frame_scale,
                time,
            },
        );

        // Emitters aren't drawn themselves: a marker shows where they are
        for entry in &render_queue {
            if active_scene
                .get_entity(entry.entity_id)
                .is_ok_and(rust_2d_game_engine::render::is_particle_emitter)
            {
                let center = entry.screen_rect(content_rect.min).center();
                let stroke = egui::Stroke::new(1.5, EMITTER_MARKER_COLOR);
                ui.painter().circle_stroke(center, 5.0, stroke);
                ui.painter()
                    .circle_filled(center, 1.5, EMITTER_MARKER_COLOR);
            }
        }

        // The UI elements, over the game in its camera frame, as the game
        // draws them (idle: not hovered or focused)
        let ui_layout = paint_ui_elements(&mut self.render_engine, ui, content_rect, active_scene);

        // The selected entities' outlines, turned with them, and the
        // handles of one selected alone, over every sprite
        if self.gui_state.selection_scene() == Some(active_scene_id) {
            let single = self.single_selected(active_scene_id);
            let selected: std::collections::HashSet<uuid::Uuid> =
                self.gui_state.selected_entities.iter().copied().collect();
            for entry in render_queue
                .iter()
                .filter(|entry| selected.contains(&entry.entity_id))
            {
                let handles = Some(entry.entity_id) == single;
                gizmo_of(entry, content_rect, handles).paint(ui.painter());
            }
            // A UI element's outline, and its corner sizing it
            for element in ui_layout
                .iter()
                .flat_map(|layout| &layout.elements)
                .filter(|element| selected.contains(&element.entity))
            {
                let stroke = egui::Stroke::new(2.0, gizmos::SELECTION_COLOR);
                ui.painter()
                    .rect_stroke(element.rect, 0.0, stroke, egui::StrokeKind::Outside);
                if Some(element.entity) == single {
                    ui.painter()
                        .rect_filled(element.corner(), 0.0, gizmos::SELECTION_COLOR);
                }
            }
        }

        // Joints, where they go when the game plays, a dotted line to the
        // entity each is joined to
        let camera = self.render_engine.camera;
        let on_screen = |(x, y): (f32, f32)| {
            let (x, y) = camera.world_to_screen((x, y));
            content_rect.min + egui::vec2(x, y)
        };
        for entity in active_scene.entities.values() {
            let Some((joint, joined)) =
                rust_2d_game_engine::physics::planned_joint(active_scene, entity)
            else {
                continue;
            };
            let ends = joint.ends.map(on_screen);
            rust_2d_game_engine::render::paint_joint_outline(ui.painter(), joint.kind, ends);
            if let Some(joined) = joined {
                ui.painter().extend(egui::Shape::dotted_line(
                    &[ends[1], on_screen(joined)],
                    rust_2d_game_engine::render::JOINT_OUTLINE_COLOR,
                    6.0,
                    1.0,
                ));
            }
        }

        // Then draw the game camera bounds
        let Some(scene_manager) = &self.gui_state.scene_manager else {
            return;
        };
        if let Some(active_scene) = scene_manager.get_active_scene() {
            let camera_lines = self.render_engine.get_game_camera_bounds(active_scene);
            for (start, end) in camera_lines {
                ui.painter().line_segment(
                    [
                        egui::pos2(content_rect.min.x + start.0, content_rect.min.y + start.1),
                        egui::pos2(content_rect.min.x + end.0, content_rect.min.y + end.1),
                    ],
                    egui::Stroke::new(2.0_f32, egui::Color32::RED),
                );
            }
        }

        self.handle_viewport_interaction(
            ui,
            content_rect,
            active_scene_id,
            &render_queue,
            ui_layout.as_ref(),
        );
    }

    /// Left-click selects the topmost entity under the cursor; left-drag
    /// moves it (camera pan stays on right-drag / Alt+drag).
    fn handle_viewport_interaction(
        &mut self,
        ui: &mut egui::Ui,
        content_rect: egui::Rect,
        active_scene_id: uuid::Uuid,
        render_queue: &[rust_2d_game_engine::render::RenderQueueEntry],
        ui_layout: Option<&UiLayout>,
    ) {
        let response = ui.interact(
            content_rect,
            ui.make_persistent_id("scene_viewport_interaction"),
            egui::Sense::click_and_drag(),
        );

        // A drag whose end this view missed (it wasn't shown then) is over,
        // an edit of the scene done
        if !response.dragged()
            && !response.drag_stopped()
            && let Some(drag) = self.viewport_drag.take()
            && !matches!(drag, ViewportDrag::Select { .. })
        {
            self.gui_state.commit_change();
        }

        self.handle_asset_drops(ui, &response, content_rect, active_scene_id, render_queue);

        // Painting a tilemap takes the place of selecting and dragging. A
        // drag that began before, like the one that selected the tilemap,
        // stays a move until it ends.
        if self.viewport_drag.is_none()
            && let Some(tilemap_id) = self.painted_tilemap(active_scene_id)
        {
            self.paint_tiles(ui, &response, content_rect, active_scene_id, tilemap_id);
            return;
        }
        self.finish_tile_stroke();

        let alt_held = ui.ctx().input(|i| i.modifiers.alt);
        let zoom = self.render_engine.camera.zoom.max(0.0001);

        // Topmost entity under a screen position: UI elements are over the
        // game
        let ui_at = |pointer: egui::Pos2| {
            ui_layout?
                .elements
                .iter()
                .rev()
                .find(|element| element.rect.contains(pointer))
        };
        let hit_test = |pointer: egui::Pos2| {
            ui_at(pointer)
                .map(|element| element.entity)
                .or_else(|| entity_at(render_queue, content_rect, pointer))
        };

        // Click: select the entity under the pointer, alone or with Ctrl
        // (Cmd) among those selected (or out of them); clicking empty
        // space clears the selection
        let command = ui.input(|i| i.modifiers.command);
        if response.clicked()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            match (hit_test(pointer), command) {
                (Some(entity_id), true) => self.gui_state.toggle_entity(active_scene_id, entity_id),
                (Some(entity_id), false) => {
                    self.gui_state.select_entity(active_scene_id, entity_id)
                }
                (None, false) => self.gui_state.clear_selection(),
                (None, true) => {}
            }
        }

        // Drag start on the corner of the selected UI element (one): sizing
        // it; on a UI element: moving it in the camera frame
        let single = self.single_selected(active_scene_id);
        if response.drag_started_by(egui::PointerButton::Primary)
            && !alt_held
            && let (Some(layout), Some(pointer)) =
                (ui_layout, ui.input(|i| i.pointer.press_origin()))
        {
            let in_frame = layout.frame_point(pointer);
            let sized = layout.elements.iter().find(|element| {
                Some(element.entity) == single && element.corner().contains(pointer)
            });
            if let Some(element) = sized {
                self.viewport_drag = Some(ViewportDrag::ResizeUi {
                    entity: element.entity,
                    start_size: element.size,
                    start_pointer: in_frame,
                });
            } else if let Some(element) = ui_at(pointer) {
                if !self.gui_state.is_selected(active_scene_id, element.entity) {
                    self.gui_state
                        .select_entity(active_scene_id, element.entity);
                }
                self.viewport_drag = Some(ViewportDrag::MoveUi {
                    entity: element.entity,
                    grab: (
                        in_frame.0 - element.position.0,
                        in_frame.1 - element.position.1,
                    ),
                });
            }
        }
        if response.dragged_by(egui::PointerButton::Primary)
            && let (Some(layout), Some(pointer)) = (ui_layout, response.interact_pointer_pos())
            && matches!(
                self.viewport_drag,
                Some(ViewportDrag::MoveUi { .. } | ViewportDrag::ResizeUi { .. })
            )
        {
            let snapping = self.gui_state.snap_to_grid != ui.input(|i| i.modifiers.shift);
            let grid = snapping.then_some(self.gui_state.grid_size);
            let drag = self.viewport_drag.clone();
            self.drag_ui(
                active_scene_id,
                drag,
                layout,
                layout.frame_point(pointer),
                grid,
            );
        }

        // Drag start on a handle of the selected entity (one): turning or
        // scaling it
        let entry = render_queue
            .iter()
            .find(|entry| Some(entry.entity_id) == single);
        let gizmo = entry.map(|entry| gizmo_of(entry, content_rect, true));
        let handle = ui
            .input(|i| i.pointer.press_origin())
            .and_then(|pointer| Some((gizmo.as_ref()?.handle_at(pointer)?, pointer)));
        if response.drag_started_by(egui::PointerButton::Primary)
            && !alt_held
            && let (Some((handle, pointer)), Some(gizmo), Some(entry)) = (handle, &gizmo, entry)
        {
            self.viewport_drag = self.start_handle_drag(
                active_scene_id,
                entry,
                (handle, pointer),
                gizmo,
                content_rect,
            );
        }

        // The world position of a point on screen
        let camera = self.render_engine.camera;
        let world_of = |pointer: egui::Pos2| {
            (
                (pointer.x - content_rect.min.x) / zoom + camera.position.0,
                (pointer.y - content_rect.min.y) / zoom + camera.position.1,
            )
        };

        // Drag start elsewhere: on an entity, moving it with the others
        // selected (an entity that isn't selected is selected first, alone
        // or with Ctrl among the others); on empty space, a box selecting
        // what it touches. Alt+drag pans instead.
        if response.drag_started_by(egui::PointerButton::Primary)
            && !alt_held
            && self.viewport_drag.is_none()
            && let Some(pointer) = ui.input(|i| i.pointer.press_origin())
        {
            match hit_test(pointer) {
                Some(entity_id) => {
                    if !self.gui_state.is_selected(active_scene_id, entity_id) {
                        if command {
                            self.gui_state.toggle_entity(active_scene_id, entity_id);
                        } else {
                            self.gui_state.select_entity(active_scene_id, entity_id);
                        }
                    }
                    self.viewport_drag =
                        self.start_move(active_scene_id, entity_id, world_of(pointer));
                }
                None => self.viewport_drag = Some(ViewportDrag::Select { from: pointer }),
            }
        }

        // Dragging a handle: turning or scaling the selection
        if response.dragged_by(egui::PointerButton::Primary)
            && let (Some(drag), Some(pointer)) =
                (self.viewport_drag.clone(), response.interact_pointer_pos())
            && drag.handled_entity().is_some()
        {
            let shift = ui.input(|i| i.modifiers.shift);
            self.drag_handle(active_scene_id, drag, pointer, shift);
        }

        // Dragging: moving what was grabbed with the pointer, the grabbed
        // entity on the grid when snapping and the others along with it
        if response.dragged_by(egui::PointerButton::Primary)
            && !alt_held
            && let (Some(ViewportDrag::Move { moving }), Some(pointer)) =
                (&self.viewport_drag, response.interact_pointer_pos())
            && let Some(&(_, grab)) = moving.first()
        {
            let pointer = world_of(pointer);
            let snapping = self.gui_state.snap_to_grid != ui.input(|i| i.modifiers.shift);
            let grid = snapping.then_some(self.gui_state.grid_size);
            let snapped = dragged_position(pointer, grab, grid);
            let shift = (
                snapped.0 - (pointer.0 - grab.0),
                snapped.1 - (pointer.1 - grab.1),
            );
            if let Some(scene) = self
                .gui_state
                .scene_manager
                .as_mut()
                .and_then(|manager| manager.get_scene_mut(active_scene_id))
            {
                for (entity_id, offset) in moving {
                    let (x, y) = (
                        pointer.0 - offset.0 + shift.0,
                        pointer.1 - offset.1 + shift.1,
                    );
                    if scene.set_world_position(*entity_id, x, y).is_err() {
                        continue;
                    }
                    // Keep the optional position Vector2 in sync
                    if let Ok(entity) = scene.get_entity_mut(*entity_id) {
                        let (x, y) = (entity.get_x(), entity.get_y());
                        if entity.get_vector2("position").is_some() {
                            let _ = entity.set_or_create_attribute(
                                "position",
                                rust_2d_game_engine::scene::AttributeValue::Vector2(x, y),
                            );
                        }
                    }
                }
            }
        }

        // A box: drawn while dragged, selecting what it touches when let
        // go (with Ctrl, besides what's selected)
        if let (Some(ViewportDrag::Select { from }), Some(pointer)) = (
            self.viewport_drag.clone(),
            response
                .interact_pointer_pos()
                .or(ui.input(|i| i.pointer.hover_pos())),
        ) {
            let area = egui::Rect::from_two_pos(from, pointer);
            let color = gizmos::SELECTION_COLOR;
            ui.painter().rect(
                area,
                0.0,
                color.gamma_multiply(0.12),
                egui::Stroke::new(1.0, color),
                egui::StrokeKind::Inside,
            );
            if response.drag_stopped() {
                let touched: Vec<uuid::Uuid> = render_queue
                    .iter()
                    .filter(|entry| {
                        let rect = entry.screen_rect(content_rect.min);
                        gizmos::turned_rect_touches(rect, entry.rotation, area)
                    })
                    .map(|entry| entry.entity_id)
                    .collect();
                self.gui_state
                    .select_entities(active_scene_id, &touched, command);
                self.viewport_drag = None;
            }
        }

        // Drag end: persist the edit (a box selected already)
        if response.drag_stopped_by(egui::PointerButton::Primary)
            && let Some(drag) = self.viewport_drag.take()
            && !matches!(drag, ViewportDrag::Select { .. })
        {
            self.gui_state.commit_change();
        }
    }

    /// The entity selected, when one alone is, in this scene.
    fn single_selected(&self, scene_id: uuid::Uuid) -> Option<uuid::Uuid> {
        match &self.gui_state.selected_entities[..] {
            [one] if self.gui_state.selection_scene() == Some(scene_id) => Some(*one),
            _ => None,
        }
    }

    /// Begin moving the selected entities, but those under another, each
    /// keeping its offset from the pointer (`pointer`, in the world): the
    /// one `grabbed` is (or is under) first.
    fn start_move(
        &self,
        scene_id: uuid::Uuid,
        grabbed: uuid::Uuid,
        pointer: (f32, f32),
    ) -> Option<ViewportDrag> {
        let scene = self.gui_state.scene_manager.as_ref()?.get_scene(scene_id)?;
        let (_, mut roots) = self.gui_state.selection_roots()?;
        if let Some(first) = roots
            .iter()
            .position(|root| *root == grabbed || scene.is_ancestor(*root, grabbed))
        {
            roots.swap(0, first);
        }
        // (A child's x / y are relative to its parent: the offsets are from
        // where they are in the world)
        let moving = roots
            .into_iter()
            .filter_map(|id| {
                let world = scene.world_transform(id)?;
                Some((id, (pointer.0 - world.x, pointer.1 - world.y)))
            })
            .collect();
        Some(ViewportDrag::Move { moving })
    }

    /// Assets dropped on the viewport, dragged from the files panel or from
    /// the system (imported first: see `import_dropped_files`): an image
    /// becomes a sprite centered where it's dropped (on the grid when
    /// snapping), a sound or a script goes to the entity under it, which is
    /// outlined while one is held over it.
    fn handle_asset_drops(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        content_rect: egui::Rect,
        scene_id: uuid::Uuid,
        render_queue: &[rust_2d_game_engine::render::RenderQueueEntry],
    ) {
        let pointer = ui.input(|i| i.pointer.hover_pos());
        if let Some(held) = response.dnd_hover_payload::<DraggedAsset>()
            && AssetType::of(&held.0) != Some(AssetType::Image)
            && let Some(entry) = pointer.and_then(|pointer| {
                let id = entity_at(render_queue, content_rect, pointer)?;
                render_queue.iter().find(|entry| entry.entity_id == id)
            })
        {
            ui.painter().rect_stroke(
                entry.screen_rect(content_rect.min),
                0.0,
                egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                egui::StrokeKind::Outside,
            );
        }
        let mut drops: Vec<(std::path::PathBuf, egui::Pos2)> = Vec::new();
        if let (Some(asset), Some(pointer)) =
            (crate::panels::dropped::<DraggedAsset>(response), pointer)
        {
            drops.push((asset.0.clone(), pointer));
        }
        drops.extend(
            self.system_drops
                .iter()
                .filter_map(|(path, at)| Some((path.clone(), (*at)?)))
                .filter(|(_, at)| content_rect.contains(*at)),
        );
        for (path, pointer) in drops {
            match AssetType::of(&path) {
                Some(AssetType::Image) => {
                    let camera = self.render_engine.camera;
                    let zoom = camera.zoom.max(0.0001);
                    let local = pointer - content_rect.min;
                    let world = (
                        local.x / zoom + camera.position.0,
                        local.y / zoom + camera.position.1,
                    );
                    let size = rust_2d_game_engine::scene::image_size(&path)
                        .map_or((0.0, 0.0), |(w, h)| (w as f32, h as f32));
                    let grid = self
                        .gui_state
                        .snap_to_grid
                        .then_some(self.gui_state.grid_size);
                    let position = dragged_position(world, (size.0 / 2.0, size.1 / 2.0), grid);
                    self.gui_state.add_sprite(scene_id, &path, position);
                }
                Some(_) => match entity_at(render_queue, content_rect, pointer) {
                    Some(entity_id) => {
                        self.gui_state.attach_asset(scene_id, entity_id, &path);
                    }
                    None => {
                        LOGGER.warning("Drop a sound or a script on an entity to attach it to it")
                    }
                },
                None => {}
            }
        }
    }

    /// Begin turning or scaling the selected entity, drawn as `entry`, from
    /// the handle grabbed at a point: what the drag needs to know of how it
    /// was.
    fn start_handle_drag(
        &mut self,
        scene_id: uuid::Uuid,
        entry: &rust_2d_game_engine::render::RenderQueueEntry,
        (handle, pointer): (Handle, egui::Pos2),
        gizmo: &Gizmo,
        content_rect: egui::Rect,
    ) -> Option<ViewportDrag> {
        let entity_id = entry.entity_id;
        let scene = self.gui_state.scene_manager.as_ref()?.get_scene(scene_id)?;
        let entity = scene.get_entity(entity_id).ok()?;
        let world = scene.world_transform_of(entity);
        match handle {
            Handle::Rotate => Some(ViewportDrag::Rotate {
                entity: entity_id,
                center: gizmo.center,
                start_rotation: world.rotation,
                start_angle: gizmos::angle_around(gizmo.center, pointer),
            }),
            Handle::Scale => {
                let start_scale = entity.get_vector2("scale").unwrap_or((1.0, 1.0));
                let zoom = self.render_engine.camera.zoom.max(0.0001);
                let pixel_size = (
                    entry.screen_size.0 / (zoom * start_scale.0),
                    entry.screen_size.1 / (zoom * start_scale.1),
                );
                let camera = self.render_engine.camera.position;
                let local = gizmo.center - content_rect.min;
                Some(ViewportDrag::Scale {
                    entity: entity_id,
                    center: gizmo.center,
                    world_center: (local.x / zoom + camera.0, local.y / zoom + camera.1),
                    rotation: gizmo.rotation,
                    start_scale,
                    pixel_size,
                    start_offset: gizmos::offset_in_sprite(gizmo.center, gizmo.rotation, pointer),
                })
            }
        }
    }

    /// Turn or scale the entity a handle drag holds, the pointer being at
    /// `pointer`: with Shift, by steps of 15° or keeping its proportions.
    fn drag_handle(
        &mut self,
        scene_id: uuid::Uuid,
        drag: ViewportDrag,
        pointer: egui::Pos2,
        shift: bool,
    ) {
        let Some(scene) = self
            .gui_state
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(scene_id))
        else {
            return;
        };
        let Some(entity_id) = drag.handled_entity() else {
            return;
        };
        let Ok(entity) = scene.get_entity(entity_id) else {
            return;
        };
        let parent_rotation = scene
            .parent(entity)
            .map_or(0.0, |parent| scene.world_transform_of(parent).rotation);
        match drag {
            ViewportDrag::Rotate {
                center,
                start_rotation,
                start_angle,
                ..
            } => {
                let world =
                    gizmos::dragged_rotation(center, start_rotation, start_angle, pointer, shift);
                if let Ok(entity) = scene.get_entity_mut(entity_id) {
                    let _ = entity.set_or_create_attribute(
                        "rotation",
                        rust_2d_game_engine::scene::AttributeValue::Float(world - parent_rotation),
                    );
                }
            }
            ViewportDrag::Scale {
                center,
                world_center,
                rotation,
                start_scale,
                pixel_size,
                start_offset,
                ..
            } => {
                let scale = gizmos::dragged_scale(
                    center,
                    rotation,
                    start_scale,
                    start_offset,
                    pointer,
                    shift,
                );
                if let Ok(entity) = scene.get_entity_mut(entity_id) {
                    let _ = entity.set_or_create_attribute(
                        "scale",
                        rust_2d_game_engine::scene::AttributeValue::Vector2(scale.0, scale.1),
                    );
                }
                // Its middle stays where it is
                let size = (pixel_size.0 * scale.0, pixel_size.1 * scale.1);
                let _ = scene.set_world_position(
                    entity_id,
                    world_center.0 - size.0 / 2.0,
                    world_center.1 - size.1 / 2.0,
                );
            }
            ViewportDrag::Move { .. }
            | ViewportDrag::Select { .. }
            | ViewportDrag::MoveUi { .. }
            | ViewportDrag::ResizeUi { .. } => {}
        }
    }

    /// Move or size a UI element to where the pointer (`pointer`, in the
    /// camera frame) takes it, on the grid (`grid`, in frame pixels).
    fn drag_ui(
        &mut self,
        scene_id: uuid::Uuid,
        drag: Option<ViewportDrag>,
        layout: &UiLayout,
        pointer: (f32, f32),
        grid: Option<f32>,
    ) {
        let snap = |value: f32| {
            grid.filter(|grid| *grid > 0.0)
                .map_or(value, |grid| (value / grid).round() * grid)
        };
        let Some(scene) = self
            .gui_state
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(scene_id))
        else {
            return;
        };
        match drag {
            Some(ViewportDrag::MoveUi { entity, grab }) => {
                let Some(placed) = layout
                    .elements
                    .iter()
                    .find(|placed| placed.entity == entity)
                else {
                    return;
                };
                let Ok(element) = scene.get_entity_mut(entity) else {
                    return;
                };
                // Its UI parents' offset: where it is in the frame, less its
                // own x / y
                let offset = (
                    placed.position.0 - element.get_x(),
                    placed.position.1 - element.get_y(),
                );
                let corner = (snap(pointer.0 - grab.0), snap(pointer.1 - grab.1));
                let _ = element.set_x(corner.0 - offset.0);
                let _ = element.set_y(corner.1 - offset.1);
            }
            Some(ViewportDrag::ResizeUi {
                entity,
                start_size,
                start_pointer,
            }) => {
                let size = (
                    snap(start_size.0 + pointer.0 - start_pointer.0).max(4.0),
                    snap(start_size.1 + pointer.1 - start_pointer.1).max(4.0),
                );
                if let Ok(element) = scene.get_entity_mut(entity) {
                    let _ = element.set_or_create_attribute(
                        rust_2d_game_engine::render::UI_SIZE,
                        rust_2d_game_engine::scene::AttributeValue::Vector2(size.0, size.1),
                    );
                }
            }
            _ => {}
        }
    }

    /// The tilemap being painted: the selected entity, when paint mode is on
    /// and it is a tilemap with a tileset in the scene the viewport shows.
    /// Without a tileset, painted tiles would be invisible, yet solid.
    fn painted_tilemap(&self, active_scene_id: uuid::Uuid) -> Option<uuid::Uuid> {
        let crate::state::SelectedItem::Entity(scene_id, entity_id) = self.gui_state.selected_item
        else {
            return None;
        };
        let entity = self
            .gui_state
            .scene_manager
            .as_ref()?
            .get_scene(scene_id)?
            .get_entity(entity_id)
            .ok()?;
        let has_tileset = entity
            .tilemap
            .as_ref()
            .is_some_and(|tilemap| !tilemap.tileset.as_os_str().is_empty());
        (self.gui_state.painting_tiles && scene_id == active_scene_id && has_tileset)
            .then_some(entity_id)
    }

    /// Paint mode: the left button puts the brush into the tilemap with the
    /// tool chosen (B, L, R and F pick one), one undo step each time: into
    /// the cells under the pointer while it's down (brush), into the line or
    /// the rectangle dragged out once the button is released (line,
    /// rectangle), or into the region clicked (fill). Esc ends paint mode.
    fn paint_tiles(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        content_rect: egui::Rect,
        scene_id: uuid::Uuid,
        tilemap_id: uuid::Uuid,
    ) {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.gui_state.painting_tiles = false;
            self.finish_tile_stroke();
            return;
        }
        // Keys pick the tool, unless they're being typed somewhere
        if ui.ctx().memory(|m| m.focused().is_none()) {
            let picked = ui.input(|i| {
                TileTool::ALL
                    .into_iter()
                    .find(|(_, _, key)| i.key_pressed(*key) && i.modifiers.is_none())
                    .map(|(tool, ..)| tool)
            });
            if let Some(tool) = picked
                && tool != self.gui_state.tile_tool
            {
                // A rectangle being dragged out is dropped
                self.tile_stroke = None;
                self.gui_state.tile_tool = tool;
            }
        }
        let tool = self.gui_state.tile_tool;
        let camera = self.render_engine.camera;
        let to_world = |pos: egui::Pos2| {
            camera.screen_to_world((pos.x - content_rect.min.x, pos.y - content_rect.min.y))
        };
        let down = ui.input(|i| i.pointer.primary_down() && !i.modifiers.alt);
        let pressing = response.is_pointer_button_down_on() && down;
        let pressed_now = pressing && ui.input(|i| i.pointer.primary_pressed());
        let brush = self.gui_state.tile_brush;
        // A stamp covers more than a cell
        let stamp = match brush {
            crate::state::TileBrush::Stamp(stamp) => Some(stamp),
            _ => None,
        };
        let Some(scene) = self
            .gui_state
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(scene_id))
        else {
            return;
        };
        // Where the map is in the world (under a parent, where it takes it)
        let Some(world) = scene.world_transform(tilemap_id) else {
            return;
        };
        let origin = (world.x, world.y);
        let Ok(entity) = scene.get_entity_mut(tilemap_id) else {
            return;
        };
        let name = entity.name.clone();
        let Some(tilemap) = entity.tilemap.as_mut() else {
            return;
        };
        let tile = (tilemap.tile_size.0 as f32, tilemap.tile_size.1 as f32);
        // The cells from `first` to `last` (any two corners) on screen
        let cells_rect = |first: (i32, i32), last: (i32, i32)| {
            let (min, max) = (
                (first.0.min(last.0), first.1.min(last.1)),
                (first.0.max(last.0), first.1.max(last.1)),
            );
            let corner = camera.world_to_screen((
                origin.0 + min.0 as f32 * tile.0,
                origin.1 + min.1 as f32 * tile.1,
            ));
            let cells = ((max.0 - min.0) as f32 + 1.0, (max.1 - min.1) as f32 + 1.0);
            egui::Rect::from_min_size(
                content_rect.min + egui::vec2(corner.0, corner.1),
                egui::vec2(
                    cells.0 * tile.0 * camera.zoom,
                    cells.1 * tile.1 * camera.zoom,
                ),
            )
        };
        let outline = |rect: egui::Rect, color: egui::Color32| {
            ui.painter().rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(1.5, color),
                egui::StrokeKind::Inside,
            );
        };

        // The cells a stamp put at `place` covers
        let stamp_rect = |place: (i32, i32), stamp: crate::state::TileStamp| {
            let last = |first: i32, count: u32| {
                (i64::from(first) + i64::from(count) - 1).min(i64::from(i32::MAX)) as i32
            };
            cells_rect(
                place,
                (last(place.0, stamp.size.0), last(place.1, stamp.size.1)),
            )
        };
        // The cell under the pointer, or the stamp put there: with the
        // brush, where the stroke's stamps go
        if let Some(pointer) = response.hover_pos() {
            let cell = tilemap.cell_at(origin, to_world(pointer));
            match stamp {
                Some(stamp) if matches!(tool, TileTool::Brush | TileTool::Line) => {
                    let anchor = self
                        .tile_stroke
                        .as_ref()
                        .and_then(|stroke| stroke.start)
                        .filter(|_| tool == TileTool::Brush)
                        .unwrap_or(cell);
                    for place in stamp.places(&[cell], anchor) {
                        outline(stamp_rect(place, stamp), egui::Color32::WHITE);
                    }
                }
                _ => outline(cells_rect(cell, cell), egui::Color32::WHITE),
            }
        }
        let hint = |offset: f32, text: String| {
            ui.painter().text(
                content_rect.left_top() + egui::vec2(8.0, offset),
                egui::Align2::LEFT_TOP,
                text,
                egui::FontId::proportional(13.0),
                egui::Color32::WHITE,
            );
        };
        hint(36.0, format!("🖊 Painting '{}' · Esc to stop", name));
        hint(
            54.0,
            format!("{} · B brush, L line, R rectangle, F fill", tool.name()),
        );

        let pointer_cell = ui
            .input(|i| i.pointer.interact_pos())
            .map(|pointer| tilemap.cell_at(origin, to_world(pointer)));
        match (tool, pointer_cell) {
            (TileTool::Brush, Some(cell)) if pressing => {
                let stroke = self.tile_stroke.get_or_insert_default();
                // The stroke's stamps are laid side by side from its first
                let anchor = *stroke.start.get_or_insert(cell);
                // Paint the cells between this frame's and the last one's,
                // so fast strokes have no gaps
                let path = cells_on_line(stroke.last_cell.unwrap_or(cell), cell);
                let (changed, error) = brush.paint_path(tilemap, &path, anchor);
                stroke.changed |= changed;
                if let Some(e) = error
                    && !stroke.reported
                {
                    LOGGER.warning(format!("Can't paint there: {}", e));
                    stroke.reported = true;
                }
                stroke.last_cell = Some(cell);
            }
            (TileTool::Line | TileTool::Rectangle, Some(cell)) if pressing => {
                let stroke = self.tile_stroke.get_or_insert_default();
                let start = *stroke.start.get_or_insert(cell);
                stroke.last_cell = Some(cell);
                if tool == TileTool::Rectangle {
                    outline(cells_rect(start, cell), egui::Color32::YELLOW);
                } else {
                    let path = cells_on_line(start, cell);
                    match stamp {
                        Some(stamp) => {
                            for place in stamp.places(&path, start) {
                                outline(stamp_rect(place, stamp), egui::Color32::YELLOW);
                            }
                        }
                        None => {
                            for cell in path {
                                outline(cells_rect(cell, cell), egui::Color32::YELLOW);
                            }
                        }
                    }
                }
            }
            (TileTool::Fill, Some(cell)) if pressed_now => {
                match brush.paint_region(tilemap, cell) {
                    Ok(true) => self.gui_state.commit_change(),
                    Ok(false) => {}
                    Err(e) => LOGGER.warning(format!("Can't fill there: {}", e)),
                }
            }
            _ if pressing => {}
            _ => {
                // Released: the line or the rectangle dragged out is painted
                if let Some(stroke) = self.tile_stroke.as_mut()
                    && matches!(tool, TileTool::Line | TileTool::Rectangle)
                    && let (Some(start), Some(end)) = (stroke.start, stroke.last_cell)
                {
                    if tool == TileTool::Line {
                        let (changed, error) =
                            brush.paint_path(tilemap, &cells_on_line(start, end), start);
                        stroke.changed |= changed;
                        if let Some(e) = error {
                            LOGGER.warning(format!("Can't paint all of that line: {}", e));
                        }
                    } else {
                        match brush.paint_rect(tilemap, start, end) {
                            Ok(changed) => stroke.changed |= changed,
                            Err(e) => LOGGER.warning(format!("Can't fill that: {}", e)),
                        }
                    }
                }
                self.finish_tile_stroke();
            }
        }
    }

    /// End the stroke being painted: one undo step if it changed anything.
    pub(super) fn finish_tile_stroke(&mut self) {
        if let Some(stroke) = self.tile_stroke.take()
            && stroke.changed
        {
            self.gui_state.commit_change();
        }
    }

    /// Give the runtime a copy of the editor's scenes to play, and the
    /// project's input actions and global scripts.
    pub(super) fn sync_scene_manager_to_runtime(&mut self) {
        if let Some(scene_manager) = &self.gui_state.scene_manager {
            self.game_runtime.set_scene_manager(scene_manager.clone());
        }
        if let Some(metadata) = &self.gui_state.project_metadata {
            self.game_runtime
                .set_input_actions(metadata.input_actions.clone());
            self.game_runtime
                .set_global_scripts(metadata.global_script_paths());
        }
    }
}

/// Color of the marker standing for a particle emitter in the viewport.
pub(super) const EMITTER_MARKER_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 170, 60);

/// Longest time step of the editor's particle preview, in seconds: after an
/// idle pause, the preview doesn't jump ahead.
const MAX_PREVIEW_DT: f32 = 0.1;

/// A tilemap stroke in progress.
#[derive(Default)]
pub(super) struct TileStroke {
    /// The cell painted last, or the end of the line or the corner of the
    /// rectangle under the pointer
    last_cell: Option<(i32, i32)>,
    /// Where the drag started: the line's other end, the rectangle's other
    /// corner, or the brush's first cell
    start: Option<(i32, i32)>,
    /// Whether any cell changed
    changed: bool,
    /// Whether a cell that couldn't be painted was reported
    reported: bool,
}

/// The cells on the straight line from one cell to another, both included.
/// Lines longer than a tilemap can be are reduced to their end.
fn cells_on_line(from: (i32, i32), to: (i32, i32)) -> Vec<(i32, i32)> {
    let (dx, dy) = (
        (to.0 as i64 - from.0 as i64).abs(),
        -(to.1 as i64 - from.1 as i64).abs(),
    );
    if dx > rust_2d_game_engine::scene::MAX_TILEMAP_SIDE as i64
        || -dy > rust_2d_game_engine::scene::MAX_TILEMAP_SIDE as i64
    {
        return vec![to];
    }
    let step = |from: i32, to: i32| if from < to { 1 } else { -1 };
    let (step_x, step_y) = (step(from.0, to.0), step(from.1, to.1));
    let (mut x, mut y) = from;
    let mut error = dx + dy;
    let mut cells = Vec::new();
    loop {
        cells.push((x, y));
        if (x, y) == to {
            return cells;
        }
        let doubled = 2 * error;
        if doubled >= dy {
            error += dy;
            x += step_x;
        }
        if doubled <= dx {
            error += dx;
            y += step_y;
        }
    }
}

/// Where a dragged entity goes: its top-left corner follows the pointer
/// (`pointer` minus the grab `offset`, in world units), rounded to the
/// nearest multiple of `grid` when snapping.
fn dragged_position(pointer: (f32, f32), offset: (f32, f32), grid: Option<f32>) -> (f32, f32) {
    let position = (pointer.0 - offset.0, pointer.1 - offset.1);
    match grid {
        Some(grid) if grid > 0.0 => (
            (position.0 / grid).round() * grid,
            (position.1 / grid).round() * grid,
        ),
        _ => position,
    }
}

/// Paint the scene's UI elements in its camera frame where the viewport
/// shows it; where each is on screen, for clicks to find them.
fn paint_ui_elements(
    render_engine: &mut rust_2d_game_engine::render::RenderEngine,
    ui: &egui::Ui,
    content_rect: egui::Rect,
    scene: &rust_2d_game_engine::scene::Scene,
) -> Option<UiLayout> {
    let frame = rust_2d_game_engine::render::camera_frame(scene)?;
    let (elements, _) = rust_2d_game_engine::render::ui_elements(scene, false);
    if elements.is_empty() {
        return None;
    }
    let camera = render_engine.camera;
    let min = camera.world_to_screen(frame.world_min);
    let origin = content_rect.min + egui::vec2(min.0, min.1);
    let scale = camera.zoom * frame.world_size.0 / frame.size.0.max(f32::MIN_POSITIVE);
    let items: Vec<_> = elements
        .iter()
        .flat_map(|element| element.items())
        .collect();
    let ctx = ui.ctx().clone();
    rust_2d_game_engine::render::paint_hud(
        &ui.painter().with_clip_rect(content_rect),
        &items,
        origin,
        scale,
        |path| render_engine.image_texture(&ctx, path),
        |_| egui::FontFamily::Proportional,
    );
    let placed = elements
        .into_iter()
        .map(|element| {
            let ((x, y), (w, h)) = element.area();
            PlacedUi {
                entity: element.entity,
                rect: egui::Rect::from_min_size(
                    origin + egui::vec2(x, y) * scale,
                    egui::vec2(w, h) * scale,
                ),
                position: (x, y),
                size: (w, h),
            }
        })
        .collect();
    Some(UiLayout {
        origin,
        scale,
        elements: placed,
    })
}

/// Where the scene's UI elements are on screen: the camera frame's top-left
/// corner there, the screen points per frame pixel, and each element, in
/// the order they're drawn.
pub(super) struct UiLayout {
    origin: egui::Pos2,
    scale: f32,
    elements: Vec<PlacedUi>,
}

/// A UI element on screen (`rect`), and in the camera frame.
struct PlacedUi {
    entity: uuid::Uuid,
    rect: egui::Rect,
    position: (f32, f32),
    size: (f32, f32),
}

impl UiLayout {
    /// A point on screen in the camera frame's pixels.
    fn frame_point(&self, pointer: egui::Pos2) -> (f32, f32) {
        let scale = self.scale.max(f32::MIN_POSITIVE);
        (
            (pointer.x - self.origin.x) / scale,
            (pointer.y - self.origin.y) / scale,
        )
    }
}

impl PlacedUi {
    /// The square at its bottom-right corner, which sizes it.
    fn corner(&self) -> egui::Rect {
        egui::Rect::from_center_size(self.rect.max, egui::Vec2::splat(9.0))
    }
}

/// The topmost entity drawn at a screen position (the queue is z-sorted,
/// lowest first).
fn entity_at(
    render_queue: &[rust_2d_game_engine::render::RenderQueueEntry],
    content_rect: egui::Rect,
    pointer: egui::Pos2,
) -> Option<uuid::Uuid> {
    render_queue.iter().rev().find_map(|entry| {
        let rect = entry.screen_rect(content_rect.min);
        gizmos::turned_rect_contains(rect, entry.rotation, pointer).then_some(entry.entity_id)
    })
}

/// The outline of an entity, where it's drawn, and with `handles`, its
/// handles (a sprite's only).
fn gizmo_of(
    entry: &rust_2d_game_engine::render::RenderQueueEntry,
    content_rect: egui::Rect,
    handles: bool,
) -> Gizmo {
    Gizmo::new(
        entry.screen_rect(content_rect.min),
        entry.rotation,
        handles && entry.quads.is_none(),
    )
}

#[cfg(test)]
mod tests {
    use super::dragged_position;

    #[test]
    fn test_cells_on_line() {
        use super::cells_on_line;
        assert_eq!(cells_on_line((0, 0), (0, 0)), vec![(0, 0)]);
        assert_eq!(
            cells_on_line((0, 0), (3, 0)),
            vec![(0, 0), (1, 0), (2, 0), (3, 0)]
        );
        assert_eq!(cells_on_line((2, 2), (0, 0)), vec![(2, 2), (1, 1), (0, 0)]);
        let steep = cells_on_line((0, 0), (1, 4));
        assert_eq!((steep.len(), steep[0], steep[4]), (5, (0, 0), (1, 4)));
        assert_eq!(
            cells_on_line((0, 0), (i32::MAX, 0)),
            vec![(i32::MAX, 0)],
            "too long"
        );
    }

    #[test]
    fn test_dragged_position_snaps_to_the_grid() {
        assert_eq!(
            dragged_position((110.0, 75.0), (10.0, 5.0), None),
            (100.0, 70.0)
        );
        assert_eq!(
            dragged_position((110.0, 75.0), (10.0, 5.0), Some(32.0)),
            (96.0, 64.0)
        );
        assert_eq!(
            dragged_position((-20.0, 9.0), (0.0, 0.0), Some(16.0)),
            (-16.0, 16.0)
        );
        assert_eq!(
            dragged_position((5.0, 5.0), (0.0, 0.0), Some(0.0)),
            (5.0, 5.0)
        );
    }
}

//! The editor application: window layout and the state tying the panels,
//! the script editor and the game runtime together.

use crate::menu_bar::MenuBar;
use crate::panels::files::FileSystem;
use crate::panels::hierarchy::SceneHierarchy;
use crate::panels::hierarchy::popup::PendingDelete;
use crate::panels::inspector::Inspector;
use crate::state::{GuiState, SelectedItem};
use eframe::egui;
use rust_2d_game_engine::logger::{ConsoleMessage, ConsoleMessageType, LOGGER};
use rust_2d_game_engine::{
    audio::AudioEngine,
    input::InputHandler,
    physics::PhysicsEngine,
    render::RenderEngine,
    runtime::{GameRuntime, RuntimeState},
    save::SaveData,
    scene::SceneManager,
};
use std::path::PathBuf;

mod console;
mod exit;
mod gizmos;
mod script_editor;
pub(crate) use script_editor::TextKind;
mod viewport;

pub struct EditorApp {
    // Window States
    show_editor: bool,
    show_debug: bool,

    // Panels
    scene_hierarchy: SceneHierarchy,
    file_system: FileSystem,
    inspector: Inspector,
    menu_bar: MenuBar,

    gui_state: GuiState,
    /// The project generation the panels were last reset for
    seen_project_generation: u64,

    /// Renders the editing view of the scene (the game has its own)
    render_engine: RenderEngine,
    /// Drives the editor camera while the game isn't playing
    input_handler: InputHandler,

    console_messages: Vec<ConsoleMessage>,
    // LOGGER revision console_messages was copied at
    console_revision: Option<u64>,
    selected_log_level: ConsoleMessageType,

    game_runtime: GameRuntime,

    editor_content: String,
    current_edited_file: Option<PathBuf>,
    editor_dirty: bool,
    // Latest Lua parse error of the editor buffer, if any
    syntax_error: Option<String>,
    show_api_palette: bool,
    // Move the script editor's cursor to the top on the next frame
    reset_editor_cursor: bool,
    // Set once the user has confirmed exiting; lets the close request through
    allow_close: bool,
    // Entity being moved in the viewport: (entity id, world-space grab offset)
    viewport_drag: Option<gizmos::ViewportDrag>,
    /// Files dropped on the window from the system this frame, imported
    /// into the project, and where the pointer was (see
    /// `import_dropped_files`)
    system_drops: Vec<(PathBuf, Option<egui::Pos2>)>,
    // The tilemap stroke being painted in the viewport
    tile_stroke: Option<viewport::TileStroke>,
    /// The Animation window
    timeline: crate::panels::timeline::Timeline,
    /// The Animator window
    animator_window: crate::panels::animator::AnimatorWindow,
    /// The Debugger window
    debugger: crate::panels::debugger::Debugger,
    /// The breakpoints the game was last given
    applied_breakpoints: Vec<(PathBuf, usize)>,
    /// Where the game was last seen paused at a breakpoint
    seen_breakpoint: Option<(PathBuf, usize)>,
    /// The line to put the script editor's cursor on, once it shows
    /// (1 the first)
    editor_cursor_line: Option<usize>,
}

impl EditorApp {
    /// Draw the scene view and the game with the GPU renderer into the
    /// window's wgpu target (see `RenderEngine::set_gpu`).
    pub fn set_gpu(&mut self, target: Option<rust_2d_game_engine::render::GpuTarget>) {
        self.render_engine.set_gpu(target);
        self.game_runtime.set_gpu(target);
    }

    pub fn new(ctx: &egui::Context) -> Self {
        // Remove shadows for all popups/windows, for both themes (done once
        // here instead of mutating visuals every frame)
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let mut visuals = theme.default_visuals();
            visuals.popup_shadow = egui::epaint::Shadow::NONE;
            visuals.window_shadow = egui::epaint::Shadow::NONE;
            ctx.set_visuals_of(theme, visuals);
        }

        let mut game_runtime = GameRuntime::new(
            SceneManager::new(),
            PhysicsEngine::new(),
            RenderEngine::new(),
            InputHandler::new(),
            AudioEngine::new(),
            60, // target fps
        );
        // Playtests read gamepads too (opened when the game first plays)
        game_runtime.set_gamepads(true);

        Self {
            show_editor: false,
            show_debug: false,
            scene_hierarchy: SceneHierarchy::new(),
            file_system: FileSystem::new(),
            inspector: Inspector::new(),
            menu_bar: MenuBar::new(),
            gui_state: GuiState::new(),
            seen_project_generation: 0,
            render_engine: {
                // Hidden and inactive entities show faded while editing
                let mut render_engine = RenderEngine::new();
                render_engine.set_show_hidden(true);
                render_engine
            },
            input_handler: InputHandler::new(),
            console_messages: Vec::new(),
            console_revision: None,
            selected_log_level: ConsoleMessageType::Info,
            game_runtime,
            editor_content: String::new(),
            current_edited_file: None,
            editor_dirty: false,
            syntax_error: None,
            show_api_palette: false,
            reset_editor_cursor: false,
            allow_close: false,
            viewport_drag: None,
            system_drops: Vec::new(),
            tile_stroke: None,
            timeline: crate::panels::timeline::Timeline::default(),
            animator_window: crate::panels::animator::AnimatorWindow::default(),
            debugger: crate::panels::debugger::Debugger::default(),
            applied_breakpoints: Vec::new(),
            seen_breakpoint: None,
            editor_cursor_line: None,
        }
    }

    /// One editor frame; `App::ui` and the headless tests call this.
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();

        // Background fill for the whole app area
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, self.get_background_color());

        self.import_dropped_files(&ctx);
        self.show_windows(&ctx);
        // Dropped files the viewport didn't take stay imported
        self.system_drops.clear();
        self.handle_requests();
        self.handle_exit_flow(&ctx);

        let revision = LOGGER.revision();
        if self.console_revision != Some(revision) {
            self.console_messages = LOGGER.get_console_messages();
            self.console_revision = Some(revision);
        }
    }

    /// Files dropped on the window from the system: copied into the
    /// project's assets folder of their kind (a file of the project is used
    /// where it is), and remembered for the viewport, which handles those
    /// dropped over it like assets dragged from the files panel.
    fn import_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        if dropped.is_empty() || !self.gui_state.project_open {
            return;
        }
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let project = self.gui_state.project_path.clone();
        for path in dropped {
            let Some(kind) = crate::project::AssetType::of(&path) else {
                LOGGER.warning(format!(
                    "{} isn't an image, a sound or a script",
                    path.display()
                ));
                continue;
            };
            let asset = if path.starts_with(&project) {
                path
            } else {
                match crate::project::import_asset(&project, &path, kind) {
                    Ok(relative) => {
                        LOGGER.info(format!("Imported {}", relative));
                        relative
                            .split('/')
                            .fold(project.clone(), |folder, part| folder.join(part))
                    }
                    Err(e) => {
                        LOGGER.error(format!("Import failed: {}", e));
                        continue;
                    }
                }
            };
            self.system_drops.push((asset, pointer));
        }
        self.file_system.refresh();
    }

    /// Requests the panels made this frame that need the shell's state.
    fn handle_requests(&mut self) {
        if self.gui_state.project_generation != self.seen_project_generation {
            self.seen_project_generation = self.gui_state.project_generation;
            self.on_project_opened();
        }

        // Images are drawn as the game will (Project > Display Settings)
        let pixel_art = self
            .gui_state
            .project_metadata
            .as_ref()
            .is_some_and(|metadata| metadata.display.pixel_art);
        self.render_engine.set_pixel_art(pixel_art);
        self.game_runtime.set_pixel_art(pixel_art);

        // Another panel (hierarchy, inspector, files) asked to open a script
        if let Some(path) = self.gui_state.open_script_request.take() {
            self.open_script(path);
            self.editor_cursor_line = self.gui_state.open_script_line.take();
        }

        // The game stops at the breakpoints set in the script editor
        let breakpoints: Vec<(PathBuf, usize)> =
            self.gui_state.breakpoints.iter().cloned().collect();
        if breakpoints != self.applied_breakpoints {
            self.game_runtime.set_breakpoints(&breakpoints);
            self.applied_breakpoints = breakpoints;
        }
        // Paused at one: the Debugger shows where
        let paused_at = self
            .game_runtime
            .breakpoint()
            .map(|hit| (hit.file.clone(), hit.line));
        if paused_at.is_some() && paused_at != self.seen_breakpoint {
            self.gui_state.show_debugger = true;
            self.debugger.tab = crate::panels::debugger::DebuggerTab::Breakpoints;
        }
        self.seen_breakpoint = paused_at;

        if let Some(path) = self.gui_state.deleted_file.take()
            && self.current_edited_file.as_ref() == Some(&path)
        {
            self.close_script();
        }

        if std::mem::take(&mut self.gui_state.save_requested) {
            let script_saved = self.save_editor_if_dirty();
            if script_saved && self.gui_state.save_project().is_ok() {
                LOGGER.info("Project saved");
            }
        }

        if std::mem::take(&mut self.gui_state.clear_save_data_requested) {
            let mut save_data = self.game_runtime.save_data();
            let location = save_data
                .path()
                .map_or("memory".to_string(), |path| path.display().to_string());
            match save_data.clear() {
                Ok(()) => LOGGER.info(format!("Cleared the save data ({})", location)),
                Err(e) => LOGGER.error(format!("Clearing the save data failed: {}", e)),
            }
        }

        if let Some(platform) = self.gui_state.export_requested.take() {
            // Export what's on screen: unsaved script edits included
            if self.save_editor_if_dirty() && self.gui_state.save_project().is_ok() {
                crate::menus::project::start_export(&mut self.gui_state, platform);
            }
        }
    }

    /// Duplicate (Ctrl+D), copy and paste (the platform's clipboard
    /// shortcuts) and delete (Delete or Backspace, after confirmation) the
    /// selected entities. Pastes go into the selected scene, or the active
    /// one.
    fn handle_entity_shortcuts(&mut self, ctx: &egui::Context) {
        let (duplicate, delete, copy, paste) = ctx.input_mut(|i| {
            let duplicate = i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::D,
            ));
            let delete = i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace);
            let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let paste = i.events.iter().find_map(|e| match e {
                egui::Event::Paste(text) => Some(text.clone()),
                _ => None,
            });
            (duplicate, delete, copy, paste)
        });

        // On every selected entity (with what's under it), while the
        // inspector shows one (not a file selected since)
        let entity_shown = matches!(self.gui_state.selected_item, SelectedItem::Entity(..));
        if entity_shown
            && copy
            && let Some(text) = self.gui_state.copy_selection()
        {
            ctx.copy_text(text);
        }
        if entity_shown && duplicate {
            self.gui_state.duplicate_selection();
        } else if entity_shown
            && delete
            && let Some(pending) = PendingDelete::of_selection(&self.gui_state)
        {
            self.scene_hierarchy.popup_manager.pending_delete = Some(pending);
        }

        if let Some(text) = paste
            && let Some(entities) =
                crate::clipboard::from_clipboard_text(&text, &self.gui_state.project_path)
            && let Some(scene_id) = self.gui_state.selected_scene().or_else(|| {
                self.gui_state
                    .scene_manager
                    .as_ref()
                    .and_then(|manager| manager.active_scene)
            })
        {
            self.gui_state.paste_entities(scene_id, entities, true);
        }
    }

    /// Reset everything that belonged to the previous project.
    fn on_project_opened(&mut self) {
        // The buffer belongs to the previous project; its path is absolute,
        // so saving it now still writes to the right file
        self.save_editor_if_dirty();
        self.close_script();
        self.show_editor = false;
        self.game_runtime.reset();
        // Playtests keep their save data in the project (exported games use
        // the user's data folder)
        self.game_runtime
            .set_save_data(SaveData::open(editor_save_file(
                &self.gui_state.project_path,
            )));
        self.render_engine.cleanup();
        self.viewport_drag = None;
        self.tile_stroke = None;
        self.timeline = crate::panels::timeline::Timeline::default();
        self.animator_window = crate::panels::animator::AnimatorWindow::default();
        self.inspector.reset();
        self.scene_hierarchy.popup_manager.close_all();
        self.file_system.reset();
        self.menu_bar.project_menu.input_actions = Default::default();
        self.menu_bar.project_menu.display_settings = Default::default();
    }

    fn show_windows(&mut self, ctx: &egui::Context) {
        let screen_rect = ctx.content_rect();
        let spacing = 4.0;
        let min_side_panel_width = 200.0;

        // A key pressed for an input action's binding is that and nothing else
        self.menu_bar
            .project_menu
            .input_actions
            .capture_key(ctx, &mut self.gui_state);

        // Scene undo/redo shortcuts, only when no text field is focused
        // (focused text fields have their own undo). The more specific
        // shortcut is checked first: `consume_shortcut` ignores extra Shift.
        if ctx.memory(|m| m.focused().is_none()) {
            let redo_pressed = ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::Z,
                )) || i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::Y,
                ))
            });
            let undo_pressed = ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::Z,
                ))
            });
            if redo_pressed {
                self.gui_state.redo();
            } else if undo_pressed {
                self.gui_state.undo();
            }

            // While the game plays, keys belong to it
            if self.game_runtime.get_state() != RuntimeState::Playing {
                self.handle_entity_shortcuts(ctx);
            }
        }

        // Another panel asked to insert a snippet at the editor cursor
        if let Some(snippet) = self.gui_state.script_insert_request.take() {
            self.insert_into_editor(ctx, &snippet);
        }

        self.set_theme(ctx);

        // Viewport (Center)
        egui::Window::new("Main Window")
            .frame(egui::Frame::NONE)
            .anchor(egui::Align2::LEFT_TOP, egui::vec2(spacing, spacing))
            .resizable(false)
            .collapsible(false)
            .movable(false)
            .title_bar(false)
            .fixed_size([
                screen_rect.width() - 2.0 * spacing,
                screen_rect.height() - 2.0 * spacing,
            ])
            .show(ctx, |ui| {
                // Menu bar at top
                ui.horizontal(|ui| {
                    self.menu_bar.show(ctx, ui, &mut self.gui_state);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.selectable_label(self.show_editor, "📝 Editor").clicked() {
                            self.show_editor = true;
                        }
                        if ui
                            .selectable_label(!self.show_editor, "🎮 Viewer")
                            .clicked()
                        {
                            self.show_editor = false;
                            self.save_editor_if_dirty();
                        }
                    });
                });

                // Only add separator if any panel is visible
                if self.gui_state.show_hierarchy_filesystem
                    || self.gui_state.show_inspector
                    || self.gui_state.show_console
                {
                    ui.separator();
                }

                // Main content area with resizable panels
                let available_rect = ui.available_rect_before_wrap();

                // Left panel (Scene/Files)
                if self.gui_state.show_hierarchy_filesystem {
                    egui::Panel::left("left_panel")
                        .resizable(true)
                        .min_size(min_side_panel_width)
                        .max_size(available_rect.width() * 0.4)
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| {
                            // Use vertical layout to split the panel
                            egui::Panel::top("scene_panel")
                                .resizable(true)
                                .min_size(200.0)
                                .max_size(ui.available_height() * 0.75)
                                .default_size(ui.available_height() * 0.5)
                                .frame(egui::Frame::NONE)
                                .show(ui, |ui| {
                                    self.scene_hierarchy.show(ctx, ui, &mut self.gui_state);
                                });

                            // Add the file system view in the bottom part
                            egui::CentralPanel::default()
                                .frame(egui::Frame::NONE)
                                .show(ui, |ui| {
                                    self.file_system.show(ctx, ui, &mut self.gui_state);
                                });
                        });
                }

                // Right panel (Inspector)
                if self.gui_state.show_inspector {
                    let inspector_margin = egui::Margin {
                        left: 6,
                        right: 4,
                        top: 0,
                        bottom: 4,
                    };

                    egui::Panel::right("right_panel")
                        .resizable(true)
                        .min_size(min_side_panel_width)
                        .max_size(available_rect.width() * 0.4)
                        .frame(egui::Frame::NONE.outer_margin(inspector_margin))
                        .show(ui, |ui| {
                            ui.heading("Inspector");
                            ui.separator();
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                self.inspector.show(ctx, ui, &mut self.gui_state);
                            });
                        });
                }

                // Bottom panel (Console)
                if self.gui_state.show_console {
                    egui::Panel::bottom("console_panel")
                        .resizable(true)
                        .min_size(100.0)
                        .default_size(200.0)
                        .max_size(ui.available_height() * 0.5)
                        .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(6, 8)))
                        .show(ui, |ui| {
                            self.show_console_panel(ui);
                        });
                }

                // Center panel (Game view/Editor) should come after all other panels
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(2, 2)))
                    .show(ui, |ui| {
                        self.show_center_panel(ctx, ui);
                    });
            });

        // Floating windows, over the panels
        self.timeline.show(ctx, &mut self.gui_state);
        self.animator_window
            .show(ctx, &mut self.gui_state, &self.game_runtime);
        self.debugger
            .show(ctx, &mut self.gui_state, &mut self.game_runtime);
    }

    fn get_background_color(&self) -> egui::Color32 {
        if self.gui_state.dark_mode {
            egui::Color32::from_gray(30) // Dark gray
        } else {
            egui::Color32::from_gray(240) // Light gray
        }
    }

    fn set_theme(&mut self, ctx: &egui::Context) {
        ctx.set_theme(if self.gui_state.dark_mode {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
    }
}

impl eframe::App for EditorApp {
    /// Runs before every frame and also while the window is minimized or
    /// hidden (when `ui` doesn't run), so closing from the taskbar still
    /// gets the unsaved-changes prompt.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.intercept_close(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

/// Where games played in the editor keep their save data: `saves/save.json`
/// in the project.
fn editor_save_file(project_path: &std::path::Path) -> PathBuf {
    project_path.join("saves").join("save.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::SelectedItem;
    use rust_2d_game_engine::scene::{AttributeType, AttributeValue};

    /// Run `frames` editor frames headlessly at the given window width.
    fn run_frames(app: &mut EditorApp, ctx: &egui::Context, width: f32, frames: usize) {
        for _ in 0..frames {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 720.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.frame(ui));
            // Nothing renders here; textures don't need uploading
            output.textures_delta.clear();
        }
    }

    /// An editor with a new project open. The project is in a temp folder
    /// removed when the returned guard is dropped; it comes first, so a test
    /// binding everything with one `let` drops it last.
    fn app_with_project() -> (tempfile::TempDir, egui::Context, EditorApp, PathBuf) {
        let ctx = egui::Context::default();
        let mut app = EditorApp::new(&ctx);
        run_frames(&mut app, &ctx, 1280.0, 2);

        let guard = tempfile::Builder::new()
            .prefix("rust2d_editor_")
            .tempdir()
            .unwrap();
        let project = guard.path().join("smoke");
        let loaded = crate::project::create_project(&project).expect("create project");
        app.gui_state.open_project(loaded);
        run_frames(&mut app, &ctx, 1280.0, 2);
        (guard, ctx, app, project)
    }

    #[test]
    fn test_editor_panels_survive_awkward_content() {
        let (_guard, ctx, mut app, project) = app_with_project();

        // A selected entity with a long non-ASCII attribute name, shown in a
        // narrow inspector (truncation used to slice inside a character)
        let scene_id = app
            .gui_state
            .scene_manager
            .as_ref()
            .unwrap()
            .active_scene
            .unwrap();
        let entity_id = {
            let scene = app
                .gui_state
                .scene_manager
                .as_mut()
                .unwrap()
                .get_scene_mut(scene_id)
                .unwrap();
            let id = scene.create_entity("角色").unwrap();
            scene
                .get_entity_mut(id)
                .unwrap()
                .create_attribute(
                    &"最大速度".repeat(12),
                    AttributeType::Float,
                    AttributeValue::Float(1.0),
                )
                .unwrap();
            id
        };
        app.gui_state.select_entity(scene_id, entity_id);
        run_frames(&mut app, &ctx, 1280.0, 3);
        run_frames(&mut app, &ctx, 820.0, 3);

        // An image wider than the GPU texture limit, selected in the files panel
        let big = project.join("assets").join("images").join("big.png");
        image::RgbaImage::new(9000, 4).save(&big).unwrap();
        app.gui_state.selected_item = SelectedItem::File(big);
        run_frames(&mut app, &ctx, 1280.0, 2);

        // Play mode
        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().expect("the starter scene plays");
        run_frames(&mut app, &ctx, 1280.0, 3);
        app.game_runtime.reset();
        run_frames(&mut app, &ctx, 1280.0, 1);
    }

    #[test]
    fn test_reopening_the_open_script_keeps_unsaved_edits() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let scripts = project.join("assets").join("scripts");
        let first = scripts.join("first.lua");
        let second = scripts.join("second.lua");
        std::fs::write(&first, "-- first").unwrap();
        std::fs::write(&second, "-- second").unwrap();

        app.open_script(first.clone());
        app.editor_content = "-- edited".to_string();
        app.editor_dirty = true;

        // Opening the same file again just shows it
        app.open_script(first.clone());
        assert_eq!(app.editor_content, "-- edited");
        assert!(app.editor_dirty);

        // Switching files saves the edits first
        app.open_script(second.clone());
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "-- edited");
        assert_eq!(app.editor_content, "-- second");
        run_frames(&mut app, &ctx, 1280.0, 2);
    }

    #[test]
    fn test_global_scripts_are_chosen_ordered_and_played() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let scripts = project.join("assets").join("scripts");
        std::fs::create_dir_all(scripts.join("ui")).unwrap();
        std::fs::write(
            scripts.join("game.lua"),
            "function init(scene_id) script_state.state.game = true end",
        )
        .unwrap();
        std::fs::write(scripts.join("ui").join("hud.lua"), "-- hud").unwrap();
        let saved = || {
            rust_2d_game_engine::project::ProjectManager::load_project(&project)
                .unwrap()
                .global_scripts
        };

        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "Project", left);
        let output = click_label(&mut app, &ctx, &output, "Global Scripts…", left);
        assert!(label_rect(&output, "None yet").is_some());
        for script in ["assets/scripts/ui/hud.lua", "assets/scripts/game.lua"] {
            let output = frame_with(&mut app, &ctx, vec![]);
            let output = click_label(&mut app, &ctx, &output, "+ Add", left);
            click_label(&mut app, &ctx, &output, script, left);
        }
        assert_eq!(
            saved(),
            ["assets/scripts/ui/hud.lua", "assets/scripts/game.lua"],
            "saved at once"
        );
        // The game's first: its hooks run first
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        let up = shape_rects(&output, "⏶").last().expect("⏶").0.center();
        click_at(&mut app, &ctx, up, left);
        assert_eq!(
            saved(),
            ["assets/scripts/game.lua", "assets/scripts/ui/hud.lua"]
        );
        let output = frame_with(&mut app, &ctx, vec![]);
        let remove = shape_rects(&output, "🗑").last().expect("🗑").0.center();
        click_at(&mut app, &ctx, remove, left);
        assert_eq!(saved(), ["assets/scripts/game.lua"]);

        // Played, it runs
        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().unwrap();
        app.game_runtime.tick(1.0 / 60.0);
        let ran: bool = app
            .game_runtime
            .scripting()
            .lua()
            .load("return script_state.state.game == true")
            .eval()
            .unwrap();
        assert!(ran);
        app.game_runtime.reset();
        run_frames(&mut app, &ctx, 1280.0, 2);
    }

    #[test]
    fn test_new_files_are_made_from_the_files_panel() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let (left, right) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
        let enter = || vec![key_press(egui::Key::Enter, egui::Modifiers::NONE)];
        // Name a new file or folder in the dialog the menu opened
        let name = |app: &mut EditorApp, text: &str| {
            frame_with(app, &ctx, vec![]);
            frame_with(app, &ctx, vec![egui::Event::Text(text.to_string())]);
        };
        // The files panel's ➕, on the row of its heading (others have one)
        let plus = |app: &mut EditorApp| {
            let output = frame_with(app, &ctx, vec![]);
            let files = label_rect(&output, "Files").expect("the files panel");
            let plus = shape_rects(&output, "➕")
                .into_iter()
                .map(|(rect, _)| rect)
                .find(|rect| (rect.center().y - files.center().y).abs() < 8.0)
                .expect("its ➕");
            click_at(app, &ctx, plus.center(), egui::PointerButton::Primary)
        };

        // A script, where scripts go: made from the template, opened
        let output = plus(&mut app);
        let output = click_label(&mut app, &ctx, &output, "New Script…", left);
        assert!(label_rect(&output, "A new script in assets/scripts/:").is_some());
        name(&mut app, "enemy");
        frame_with(&mut app, &ctx, enter());
        let script = project.join("assets").join("scripts").join("enemy.lua");
        let source = std::fs::read_to_string(&script).expect("made");
        assert!(source.contains("function update(scene_id, entity_id)"));
        frame_with(&mut app, &ctx, vec![]);
        assert_eq!(app.current_edited_file.as_ref(), Some(&script), "opened");
        assert!(matches!(
            &app.gui_state.selected_item,
            crate::state::SelectedItem::File(selected) if *selected == script
        ));

        // Again: the name is taken, and nothing's overwritten
        std::fs::write(&script, "-- edited").unwrap();
        let output = plus(&mut app);
        click_label(&mut app, &ctx, &output, "New Script…", left);
        name(&mut app, "enemy");
        frame_with(&mut app, &ctx, enter());
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "'enemy.lua' is there already").is_some());
        assert_eq!(std::fs::read_to_string(&script).unwrap(), "-- edited");
        let output = click_label(&mut app, &ctx, &output, "Cancel", left);
        assert!(label_rect(&output, "Cancel").is_none(), "closed");

        // A folder in the folder right-clicked
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "assets", right);
        click_label(&mut app, &ctx, &output, "New Folder…", left);
        name(&mut app, "levels");
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "Create", left);
        assert!(project.join("assets").join("levels").is_dir());

        // A data file, in assets/data, made for it
        let output = plus(&mut app);
        click_label(&mut app, &ctx, &output, "New Data File…", left);
        name(&mut app, "items");
        frame_with(&mut app, &ctx, enter());
        let items = project.join("assets").join("data").join("items.json");
        assert_eq!(std::fs::read_to_string(&items).unwrap(), "{\n}\n");
        frame_with(&mut app, &ctx, vec![]);
        assert_eq!(app.current_edited_file.as_ref(), Some(&items));
        run_frames(&mut app, &ctx, 1280.0, 2);
    }

    #[test]
    fn test_data_files_open_in_the_script_editor_checked_as_json() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let data = project.join("assets").join("data");
        std::fs::create_dir_all(&data).unwrap();
        let items = data.join("items.json");
        let notes = data.join("notes.txt");
        std::fs::write(&items, "{\"sword\": 3,\n}").unwrap();
        std::fs::write(&notes, "end end").unwrap();
        let kind = |name: &str| TextKind::of(std::path::Path::new(name));
        assert_eq!(kind("items.json"), Some(TextKind::Json));
        assert_eq!(kind("table.CSV"), Some(TextKind::Plain));
        assert_eq!(kind("hero.lua"), Some(TextKind::Lua));
        assert_eq!(kind("hero.png"), None);

        // Checked as JSON, and without breakpoints
        app.open_script(items.clone());
        let error = app.syntax_error.clone().expect("a trailing comma");
        assert!(
            error.starts_with("Invalid JSON") && error.contains("line 2"),
            "{}",
            error
        );
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "2", left);
        assert!(app.gui_state.breakpoints.is_empty());
        app.editor_content = "{\"sword\": 3}".to_string();
        app.check_editor_content();
        assert_eq!(app.syntax_error, None);

        // Text isn't checked at all
        app.open_script(notes);
        assert_eq!(app.syntax_error, None);
        run_frames(&mut app, &ctx, 1280.0, 2);
    }

    #[test]
    fn test_opening_another_project_resets_the_session() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let script = project.join("assets").join("scripts").join("a.lua");
        std::fs::write(&script, "-- a").unwrap();
        app.open_script(script.clone());
        app.editor_content = "-- unsaved".to_string();
        app.editor_dirty = true;
        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().unwrap();

        let other = project.with_file_name("other");
        let loaded = crate::project::create_project(&other).unwrap();
        app.gui_state.open_project(loaded);
        run_frames(&mut app, &ctx, 1280.0, 2);

        assert_eq!(
            app.game_runtime.get_state(),
            rust_2d_game_engine::runtime::RuntimeState::Stopped
        );
        assert!(app.current_edited_file.is_none());
        assert_eq!(std::fs::read_to_string(&script).unwrap(), "-- unsaved");
    }

    /// The game camera's frame as the viewport paints it in one frame: its
    /// red 2 px line segments.
    fn painted_camera_frame(app: &mut EditorApp, ctx: &egui::Context) -> Vec<[egui::Pos2; 2]> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.frame(ui));
        output.textures_delta.clear();
        // Pure red, whatever its opacity: the main window is still fading in
        // after the few frames a test runs
        let red = |color: egui::Color32| color.r() > 0 && color.g() == 0 && color.b() == 0;
        output
            .shapes
            .into_iter()
            .filter_map(|clipped| match clipped.shape {
                egui::Shape::LineSegment { points, stroke }
                    if red(stroke.color) && stroke.width == 2.0 =>
                {
                    Some(points)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn test_play_mode_frames_the_camera_where_the_game_moved_it() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let script = project.join("assets").join("scripts").join("pan.lua");
        std::fs::write(
            &script,
            r#"
            function update(scene_id, entity_id)
                if script_state.state.pan then
                    script_state.state.pan = false
                    set_x(scene_id, entity_id, get_attribute(scene_id, entity_id, "x") + 100)
                end
            end
            "#,
        )
        .unwrap();
        {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_active_scene_mut().unwrap();
            let camera = scene.default_camera.unwrap();
            scene
                .get_entity_mut(camera)
                .unwrap()
                .set_script(script)
                .unwrap();
        }
        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().unwrap();

        let before = painted_camera_frame(&mut app, &ctx);
        assert_eq!(before.len(), 4, "the frame's four sides");
        app.game_runtime
            .scripting()
            .lua()
            .load("script_state.state.pan = true")
            .exec()
            .unwrap();
        let after = painted_camera_frame(&mut app, &ctx);

        // The game panned its camera 100 world units to the right
        let shift = 100.0 * app.render_engine.camera.zoom;
        assert_eq!(after.len(), 4);
        for (old, new) in before.iter().zip(&after) {
            for (a, b) in old.iter().zip(new) {
                assert!(
                    (b.x - a.x - shift).abs() < 0.01 && (b.y - a.y).abs() < 0.01,
                    "{:?} -> {:?}",
                    a,
                    b
                );
            }
        }
        app.game_runtime.reset();
    }

    /// One frame with `events`, returning egui's output.
    fn frame_with(
        app: &mut EditorApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.frame(ui));
        output.textures_delta.clear();
        output
    }

    fn key_press(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// (x, y) of every entity named `name` in a scene, sorted.
    fn positions(app: &EditorApp, scene_id: uuid::Uuid, name: &str) -> Vec<(f32, f32)> {
        let manager = app.gui_state.scene_manager.as_ref().unwrap();
        let mut found: Vec<(f32, f32)> = manager
            .get_scene(scene_id)
            .unwrap()
            .entities
            .values()
            .filter(|entity| entity.name == name)
            .map(|entity| (entity.get_x(), entity.get_y()))
            .collect();
        found.sort_by(|a, b| a.partial_cmp(b).unwrap());
        found
    }

    #[test]
    fn test_duplicate_copy_paste_and_delete_shortcuts() {
        use rust_2d_game_engine::scene::AttributeValue;

        let (_guard, ctx, mut app, _project) = app_with_project();
        let (scene_id, coin, level) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let level = manager.create_scene("level 2").unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let coin = scene.create_entity("coin").unwrap();
            let entity = scene.get_entity_mut(coin).unwrap();
            entity.set_position(40.0, 60.0, 0.0).unwrap();
            entity
                .set_or_create_attribute("value", AttributeValue::Integer(5))
                .unwrap();
            (scene_id, coin, level)
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, coin);

        // Ctrl+D: a copy, moved off the original, selected; one undo step
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::D, egui::Modifiers::COMMAND)],
        );
        assert_eq!(
            positions(&app, scene_id, "coin"),
            vec![(40.0, 60.0), (56.0, 76.0)]
        );
        let crate::state::SelectedItem::Entity(_, copy) = app.gui_state.selected_item else {
            panic!("the copy is selected");
        };
        assert_ne!(copy, coin);
        app.gui_state.undo();
        assert_eq!(positions(&app, scene_id, "coin"), vec![(40.0, 60.0)]);

        // Copy puts the entity on the system clipboard
        app.gui_state.select_entity(scene_id, coin);
        let output = frame_with(&mut app, &ctx, vec![egui::Event::Copy]);
        let text = output
            .platform_output
            .commands
            .iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
            .expect("copied to the clipboard");

        // Pasted into another scene: same place; into its own scene: moved
        app.gui_state.select_scene(level);
        frame_with(&mut app, &ctx, vec![egui::Event::Paste(text.clone())]);
        assert_eq!(positions(&app, level, "coin"), vec![(40.0, 60.0)]);
        let pasted = {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let scene = manager.get_scene(level).unwrap();
            let coin = scene.entities.values().find(|e| e.name == "coin").unwrap();
            coin.get_float("value")
        };
        assert_eq!(pasted, Some(5.0), "attributes come along");
        app.gui_state.select_scene(scene_id);
        frame_with(&mut app, &ctx, vec![egui::Event::Paste(text)]);
        assert_eq!(
            positions(&app, scene_id, "coin"),
            vec![(40.0, 60.0), (56.0, 76.0)]
        );

        // Other text on the clipboard isn't an entity
        frame_with(
            &mut app,
            &ctx,
            vec![egui::Event::Paste("hello".to_string())],
        );
        assert_eq!(positions(&app, scene_id, "coin").len(), 2);

        // The menu's Paste uses the last entity copied
        assert!(app.gui_state.paste_copied_entity(level).is_some());
        assert_eq!(
            positions(&app, level, "coin"),
            vec![(40.0, 60.0), (56.0, 76.0)]
        );

        // Delete asks first
        app.gui_state.select_entity(scene_id, coin);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Delete, egui::Modifiers::NONE)],
        );
        assert!(matches!(
            app.scene_hierarchy.popup_manager.pending_delete,
            Some(PendingDelete::Entity(_, id, _)) if id == coin
        ));
        app.scene_hierarchy.popup_manager.pending_delete = None;

        // While the game plays, the keys are the game's
        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().unwrap();
        app.gui_state.select_entity(scene_id, coin);
        frame_with(
            &mut app,
            &ctx,
            vec![
                key_press(egui::Key::Delete, egui::Modifiers::NONE),
                key_press(egui::Key::D, egui::Modifiers::COMMAND),
            ],
        );
        assert!(app.scene_hierarchy.popup_manager.pending_delete.is_none());
        assert_eq!(positions(&app, scene_id, "coin").len(), 2);
        app.game_runtime.reset();
    }

    /// One frame with `events` and `modifiers` held.
    fn frame_with_modifiers(
        app: &mut EditorApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                .chain(events)
                .collect(),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.frame(ui));
        output.textures_delta.clear();
        output
    }

    /// Drag with the left button from `from` by `delta` screen pixels.
    fn drag(
        app: &mut EditorApp,
        ctx: &egui::Context,
        from: egui::Pos2,
        delta: egui::Vec2,
        modifiers: egui::Modifiers,
    ) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        let mut frames = vec![
            vec![egui::Event::PointerMoved(from)],
            vec![button(from, true)],
        ];
        for step in 1..=5 {
            frames.push(vec![egui::Event::PointerMoved(
                from + delta * step as f32 / 5.0,
            )]);
        }
        frames.push(vec![button(from + delta, false)]);
        frames.push(vec![]);
        for events in frames {
            frame_with_modifiers(app, ctx, events, modifiers);
        }
    }

    #[test]
    fn test_ui_elements_are_placed_and_sized_in_the_camera_frame() {
        let (_guard, ctx, mut app, _project) = app_with_project();
        let scene_id = app
            .gui_state
            .scene_manager
            .as_ref()
            .unwrap()
            .active_scene
            .unwrap();
        // A panel at (40, 30) of the camera frame, a "Play" button 20 in it
        let (panel, play) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let presets = rust_2d_game_engine::scene::attribute_presets();
            let preset = |name: &str| presets.iter().find(|preset| preset.name == name).unwrap();
            let panel = scene.create_entity("panel").unwrap();
            let entity = scene.get_entity_mut(panel).unwrap();
            entity.apply_preset(preset("Panel"));
            entity.set_position(40.0, 30.0, 0.0).unwrap();
            let play = scene.create_entity("play").unwrap();
            let entity = scene.get_entity_mut(play).unwrap();
            entity.apply_preset(preset("Button"));
            entity.set_position(20.0, 20.0, 1.0).unwrap();
            entity
                .set_or_create_attribute("text", AttributeValue::String("Play".into()))
                .unwrap();
            entity.parent = Some(panel);
            (panel, play)
        };
        app.gui_state.commit_change();
        // Drawn in the camera frame, as the game draws it: the view on its
        // corner, at so many screen points per frame pixel
        let scale = {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let frame =
                rust_2d_game_engine::render::camera_frame(manager.get_scene(scene_id).unwrap())
                    .unwrap();
            app.render_engine.camera.position = frame.world_min;
            app.render_engine.camera.zoom * frame.world_size.0 / frame.size.0
        };
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        let label = label_rect(&output, "Play").expect("the button's text");
        let element = |app: &EditorApp, id: uuid::Uuid| {
            app.gui_state
                .scene_manager
                .as_ref()
                .unwrap()
                .get_scene(scene_id)
                .unwrap()
                .get_entity(id)
                .unwrap()
                .clone()
        };

        // A click selects it; a drag (Shift: off the grid) moves it in the
        // frame, its x / y still from its panel's corner
        click_at(&mut app, &ctx, label.center(), egui::PointerButton::Primary);
        assert!(app.gui_state.is_selected(scene_id, play));
        drag(
            &mut app,
            &ctx,
            label.center(),
            egui::vec2(30.0, 15.0) * scale,
            egui::Modifiers::SHIFT,
        );
        let moved = element(&app, play);
        assert!(
            (moved.get_x() - 50.0).abs() < 0.01 && (moved.get_y() - 35.0).abs() < 0.01,
            "({}, {})",
            moved.get_x(),
            moved.get_y()
        );
        assert_eq!(element(&app, panel).get_x(), 40.0, "the panel stays");

        // Its corner sizes it, on the grid: the corner from its middle (its
        // text's), where it was moved
        let size = moved.get_vector2("ui_size").unwrap();
        let corner = label.center()
            + egui::vec2(size.0, size.1) * scale / 2.0
            + egui::vec2(30.0, 15.0) * scale;
        drag(
            &mut app,
            &ctx,
            corner,
            egui::vec2(50.0, 20.0) * scale,
            egui::Modifiers::NONE,
        );
        let sized = element(&app, play).get_vector2("ui_size").unwrap();
        assert_eq!(
            sized,
            (224.0, 64.0),
            "180 x 50 and 50 x 20 more, on the 32 grid"
        );
    }

    #[test]
    fn test_dragging_snaps_to_the_grid_unless_shift_is_held() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let image = project.join("assets").join("images").join("box.png");
        image::RgbaImage::new(40, 40).save(&image).unwrap();
        let (scene_id, id) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let id = scene.create_entity("box").unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            entity.set_position(200.0, 150.0, 0.0).unwrap();
            entity.add_image(image).unwrap();
            (scene_id, id)
        };
        app.gui_state.commit_change();

        // The sprite on screen: the only mesh with an image texture (text,
        // e.g. the console's, is drawn from the font texture)
        let output = frame_with(&mut app, &ctx, vec![]);
        let sprite = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            })
            .expect("the sprite is painted");
        let zoom = app.render_engine.camera.zoom;
        let position = |app: &EditorApp| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let entity = manager.get_scene(scene_id).unwrap().get_entity(id).unwrap();
            (entity.get_x(), entity.get_y())
        };

        // Snapping is on by default, to the 32 px grid
        drag(
            &mut app,
            &ctx,
            sprite.center(),
            egui::vec2(60.0, 45.0),
            egui::Modifiers::NONE,
        );
        let (x, y) = position(&app);
        let raw = (200.0 + 60.0 / zoom, 150.0 + 45.0 / zoom);
        assert_eq!(
            (x % 32.0, y % 32.0),
            (0.0, 0.0),
            "on the grid: ({}, {})",
            x,
            y
        );
        assert!((x - raw.0).abs() <= 16.0 && (y - raw.1).abs() <= 16.0);

        // Shift drags freely
        let from = sprite.center() + egui::vec2(60.0, 45.0);
        drag(
            &mut app,
            &ctx,
            from,
            egui::vec2(13.0, 7.0),
            egui::Modifiers::SHIFT,
        );
        let (free_x, free_y) = position(&app);
        assert!(
            (free_x - (x + 13.0 / zoom)).abs() < 0.01 && (free_y - (y + 7.0 / zoom)).abs() < 0.01,
            "({}, {}) from ({}, {})",
            free_x,
            free_y,
            x,
            y
        );
    }

    #[test]
    fn test_the_selection_is_turned_and_scaled_by_its_handles() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let image = project.join("assets").join("images").join("box.png");
        image::RgbaImage::new(40, 40).save(&image).unwrap();
        let (scene_id, id) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let id = scene.create_entity("box").unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            entity.set_position(200.0, 150.0, 0.0).unwrap();
            entity.add_image(image).unwrap();
            (scene_id, id)
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, id);
        let output = frame_with(&mut app, &ctx, vec![]);
        let sprite = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            })
            .expect("the sprite is painted");
        let entity = |app: &EditorApp| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            manager
                .get_scene(scene_id)
                .unwrap()
                .get_entity(id)
                .unwrap()
                .clone()
        };
        let center = sprite.center();

        // The handle above it, dragged round to its right: a quarter turn
        let handle = egui::pos2(center.x, sprite.min.y - 24.0);
        let reach = center.y - handle.y;
        let right = egui::pos2(center.x + reach, center.y);
        drag(
            &mut app,
            &ctx,
            handle,
            right - handle,
            egui::Modifiers::NONE,
        );
        let rotation = entity(&app).get_float("rotation").unwrap();
        assert!((rotation - 90.0).abs() < 0.01, "{}", rotation);
        assert_eq!((entity(&app).get_x(), entity(&app).get_y()), (200.0, 150.0));
        app.gui_state.undo();
        app.gui_state.select_entity(scene_id, id);
        assert_eq!(
            entity(&app).get_float("rotation").unwrap_or(0.0),
            0.0,
            "one step"
        );

        // The corner handle, dragged twice as far from the middle: twice
        // as big, around its middle
        frame_with(&mut app, &ctx, vec![]);
        let corner = sprite.max;
        drag(
            &mut app,
            &ctx,
            corner,
            corner - center,
            egui::Modifiers::NONE,
        );
        let scaled = entity(&app);
        let scale = scaled.get_vector2("scale").unwrap();
        assert!(
            (scale.0 - 2.0).abs() < 0.01 && (scale.1 - 2.0).abs() < 0.01,
            "{:?}",
            scale
        );
        assert!(
            (scaled.get_x() - 180.0).abs() < 0.01 && (scaled.get_y() - 130.0).abs() < 0.01,
            "({}, {})",
            scaled.get_x(),
            scaled.get_y()
        );
    }

    /// A file dropped on the window from the system, as a test makes one.
    #[derive(Debug)]
    struct SystemFile(PathBuf);

    impl egui::DroppedFile for SystemFile {
        fn path(&self) -> &std::path::Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }

    #[test]
    fn test_assets_are_dropped_on_the_viewport_and_on_entities() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let images = project.join("assets").join("images");
        image::RgbaImage::new(40, 20)
            .save(images.join("crate.png"))
            .unwrap();
        let script = project.join("assets").join("scripts").join("mover.lua");
        std::fs::write(&script, "function update(scene_id, entity_id) end").unwrap();
        let scene_id = app
            .gui_state
            .scene_manager
            .as_ref()
            .unwrap()
            .active_scene
            .unwrap();
        let named = |app: &EditorApp, name: &str| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let scene = manager.get_scene(scene_id).unwrap();
            scene.entities.values().find(|e| e.name == name).cloned()
        };
        app.gui_state.snap_to_grid = false;
        // Listed at once, not at the next scan
        app.file_system.refresh();

        // An image dragged from the files panel to the viewport: a sprite
        // centered where it's dropped
        let output = frame_with(&mut app, &ctx, vec![]);
        let row = label_rect(&output, "crate.png").expect("listed").center();
        let drop = egui::pos2(700.0, 400.0);
        drag(&mut app, &ctx, row, drop - row, egui::Modifiers::NONE);
        let sprite = named(&app, "crate").expect("made");
        assert_eq!(sprite.images, vec![images.join("crate.png")]);
        let output = frame_with(&mut app, &ctx, vec![]);
        let drawn = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            })
            .expect("the sprite is drawn");
        assert!(
            (drawn.center() - drop).length() < 1.0,
            "centered where dropped: {:?}, {:?}",
            drawn,
            drop
        );

        // A script dragged onto the entity in the hierarchy runs on it
        let output = frame_with(&mut app, &ctx, vec![]);
        let from = label_rect(&output, "mover.lua").expect("listed").center();
        let onto = label_rect(&output, "🖼 crate")
            .expect("in the tree")
            .center();
        drag(&mut app, &ctx, from, onto - from, egui::Modifiers::NONE);
        assert_eq!(named(&app, "crate").unwrap().scripts, vec![script.clone()]);
        app.gui_state.undo();
        assert!(
            named(&app, "crate").unwrap().scripts.is_empty(),
            "one undo step"
        );

        // A file of the system dropped on the viewport: imported, then a
        // sprite there
        let outside = tempfile::Builder::new()
            .prefix("rust2d_editor_")
            .tempdir()
            .unwrap();
        let barrel = outside.path().join("barrel.png");
        image::RgbaImage::new(10, 10).save(&barrel).unwrap();
        let at = egui::pos2(600.0, 300.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events: vec![egui::Event::PointerMoved(at)],
            dropped_files: vec![std::sync::Arc::new(SystemFile(barrel.clone()))],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.frame(ui));
        output.textures_delta.clear();
        let imported = images.join("barrel.png");
        assert!(imported.is_file(), "copied into the project");
        assert_eq!(named(&app, "barrel").expect("made").images, vec![imported]);
    }

    #[test]
    fn test_several_entities_are_selected_and_handled_together() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let image = project.join("assets").join("images").join("box.png");
        image::RgbaImage::new(32, 32).save(&image).unwrap();
        let (scene_id, ids) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let ids: Vec<uuid::Uuid> = [(64.0, 64.0), (192.0, 64.0), (320.0, 64.0)]
                .iter()
                .enumerate()
                .map(|(i, (x, y))| {
                    let id = scene.create_entity(&format!("box{}", i)).unwrap();
                    let entity = scene.get_entity_mut(id).unwrap();
                    entity.set_position(*x, *y, 0.0).unwrap();
                    entity.add_image(image.clone()).unwrap();
                    id
                })
                .collect();
            (scene_id, ids)
        };
        app.gui_state.commit_change();
        let left = egui::PointerButton::Primary;
        let world = |app: &EditorApp, id: uuid::Uuid| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let entity = manager.get_scene(scene_id).unwrap().get_entity(id).unwrap();
            (entity.get_x(), entity.get_y())
        };
        // Where each box is drawn
        let drawn = |app: &mut EditorApp| {
            let output = frame_with(app, &ctx, vec![]);
            // Sprites of one image share a mesh: a quad each
            let mut quads: Vec<egui::Rect> = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                        Some(mesh.vertices.chunks(4).map(|quad| {
                            egui::Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>())
                        }))
                    }
                    _ => None,
                })
                .flatten()
                .collect();
            quads.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
            quads
        };
        let boxes = drawn(&mut app);
        assert_eq!(boxes.len(), 3);
        let ctrl_click = |app: &mut EditorApp, pos: egui::Pos2| {
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: left,
                pressed,
                modifiers: egui::Modifiers::COMMAND,
            };
            frame_with_modifiers(
                app,
                &ctx,
                vec![egui::Event::PointerMoved(pos)],
                egui::Modifiers::COMMAND,
            );
            frame_with_modifiers(app, &ctx, vec![press(true)], egui::Modifiers::COMMAND);
            frame_with_modifiers(app, &ctx, vec![press(false)], egui::Modifiers::COMMAND);
        };

        // A click, then Ctrl+clicks: two selected, then three, then one out
        click_at(&mut app, &ctx, boxes[0].center(), left);
        ctrl_click(&mut app, boxes[2].center());
        assert_eq!(app.gui_state.selected_entities, [ids[0], ids[2]]);
        ctrl_click(&mut app, boxes[1].center());
        ctrl_click(&mut app, boxes[2].center());
        assert_eq!(app.gui_state.selected_entities, [ids[0], ids[1]]);
        assert!(matches!(
            app.gui_state.selected_item,
            SelectedItem::Entity(_, id) if id == ids[1]
        ));

        // Dragged by one, they move together, in one undo step
        let zoom = app.render_engine.camera.zoom;
        drag(
            &mut app,
            &ctx,
            boxes[1].center(),
            egui::vec2(64.0, 32.0) * zoom,
            egui::Modifiers::NONE,
        );
        assert_eq!(world(&app, ids[0]), (128.0, 96.0));
        assert_eq!(world(&app, ids[1]), (256.0, 96.0));
        assert_eq!(world(&app, ids[2]), (320.0, 64.0), "not selected");
        app.gui_state.undo();
        assert_eq!(world(&app, ids[0]), (64.0, 64.0));

        // A box dragged over empty space selects what it touches
        let boxes = drawn(&mut app);
        let from = boxes[1].min - egui::vec2(10.0, 10.0);
        drag(
            &mut app,
            &ctx,
            from,
            boxes[2].max - from + egui::vec2(5.0, 5.0),
            egui::Modifiers::NONE,
        );
        assert_eq!(app.gui_state.selected_entities, [ids[1], ids[2]]);

        // ...dragged in the hierarchy under the first one, together
        let output = frame_with(&mut app, &ctx, vec![]);
        let from = label_rect(&output, "🖼 box2").unwrap().center();
        let onto = label_rect(&output, "🖼 box0").unwrap().center();
        drag(&mut app, &ctx, from, onto - from, egui::Modifiers::NONE);
        {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let scene = manager.get_scene(scene_id).unwrap();
            for id in &ids[1..] {
                assert_eq!(scene.get_entity(*id).unwrap().parent, Some(ids[0]));
            }
        }

        // Ctrl+click in the hierarchy: the first one and one under it.
        // Duplicated, the first one is copied with all under it, once
        let boxes_in = |app: &EditorApp| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let scene = manager.get_scene(scene_id).unwrap();
            let mut boxes: Vec<(f32, f32)> = scene
                .entities
                .values()
                .filter(|e| e.name.starts_with("box"))
                .map(|e| {
                    let world = scene.world_transform(e.id).unwrap();
                    (world.x, world.y)
                })
                .collect();
            boxes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            boxes
        };
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "🖼 box0", left);
        let output = frame_with(&mut app, &ctx, vec![]);
        ctrl_click(&mut app, label_rect(&output, "🖼 box1").unwrap().center());
        assert_eq!(app.gui_state.selected_entities, [ids[0], ids[1]]);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::D, egui::Modifiers::COMMAND)],
        );
        assert_eq!(boxes_in(&app).len(), 6, "box0 and the two under it, once");
        assert_eq!(app.gui_state.selected_entities.len(), 1, "the copy");
        app.gui_state.undo();
        assert_eq!(boxes_in(&app).len(), 3);

        // Two under the first one, copied and pasted together: top-level,
        // where they were in the world (moved off them), in one step
        app.gui_state.select_entities(scene_id, &ids[1..], false);
        let output = frame_with(&mut app, &ctx, vec![egui::Event::Copy]);
        let text = output
            .platform_output
            .commands
            .iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
            .expect("copied to the clipboard");
        frame_with(&mut app, &ctx, vec![egui::Event::Paste(text)]);
        assert_eq!(
            boxes_in(&app),
            [
                (64.0, 64.0),
                (192.0, 64.0),
                (208.0, 80.0),
                (320.0, 64.0),
                (336.0, 80.0)
            ]
        );
        assert_eq!(app.gui_state.selected_entities.len(), 2, "the copies");
        {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let scene = manager.get_scene(scene_id).unwrap();
            for id in &app.gui_state.selected_entities {
                assert_eq!(scene.get_entity(*id).unwrap().parent, None);
            }
        }
        app.gui_state.undo();
        assert_eq!(boxes_in(&app).len(), 3, "one undo step");

        // Deleted together, after asking
        app.gui_state.select_entities(scene_id, &ids[1..], false);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Delete, egui::Modifiers::NONE)],
        );
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "Delete 2 entities?").is_some());
        click_label(&mut app, &ctx, &output, "Delete", left);
        let manager = app.gui_state.scene_manager.as_ref().unwrap();
        let scene = manager.get_scene(scene_id).unwrap();
        assert!(scene.get_entity(ids[0]).is_ok());
        assert!(ids[1..].iter().all(|id| scene.get_entity(*id).is_err()));
    }

    /// Where a label with exactly this text was painted.
    fn label_rect(output: &egui::FullOutput, text: &str) -> Option<egui::Rect> {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => {
                    Some(shape.visual_bounding_rect())
                }
                _ => None,
            })
    }

    /// Where every text shape with this text was painted in the last frame,
    /// and the rectangle it was clipped to.
    fn shape_rects(output: &egui::FullOutput, text: &str) -> Vec<(egui::Rect, egui::Rect)> {
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => {
                    Some((shape.visual_bounding_rect(), clipped.clip_rect))
                }
                _ => None,
            })
            .collect()
    }

    /// Click the label with this text (as painted in the last frame), with
    /// `button`, and run frames until whatever it opened has been drawn;
    /// returns the last frame's output.
    fn click_label(
        app: &mut EditorApp,
        ctx: &egui::Context,
        output: &egui::FullOutput,
        text: &str,
        button: egui::PointerButton,
    ) -> egui::FullOutput {
        let pos = label_rect(output, text)
            .unwrap_or_else(|| panic!("no label {:?} on screen", text))
            .center();
        click_at(app, ctx, pos, button)
    }

    /// Click at a screen position, and let the result be drawn.
    fn click_at(
        app: &mut EditorApp,
        ctx: &egui::Context,
        pos: egui::Pos2,
        button: egui::PointerButton,
    ) -> egui::FullOutput {
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame_with(app, ctx, vec![egui::Event::PointerMoved(pos)]);
        frame_with(app, ctx, vec![press(true)]);
        frame_with(app, ctx, vec![press(false)]);
        frame_with(app, ctx, vec![]);
        frame_with(app, ctx, vec![])
    }

    /// Hover the label with this text until its submenu is drawn.
    fn hover_label(
        app: &mut EditorApp,
        ctx: &egui::Context,
        output: &egui::FullOutput,
        text: &str,
    ) -> egui::FullOutput {
        let pos = label_rect(output, text)
            .unwrap_or_else(|| panic!("no label {:?} on screen", text))
            .center();
        for _ in 0..4 {
            frame_with(app, ctx, vec![egui::Event::PointerMoved(pos)]);
        }
        frame_with(app, ctx, vec![])
    }

    #[test]
    fn test_the_animation_window_makes_and_keys_clips() {
        use rust_2d_game_engine::animation::{AnimationClip, KeyValue};

        let (_guard, ctx, mut app, project) = app_with_project();
        let left = egui::PointerButton::Primary;
        // A hero that can turn, selected, with the Animation window open
        let scene_id = app
            .gui_state
            .scene_manager
            .as_ref()
            .unwrap()
            .active_scene
            .unwrap();
        fn scene(
            app: &mut EditorApp,
            scene_id: uuid::Uuid,
        ) -> &mut rust_2d_game_engine::scene::Scene {
            app.gui_state
                .scene_manager
                .as_mut()
                .unwrap()
                .get_scene_mut(scene_id)
                .unwrap()
        }
        let hero = scene(&mut app, scene_id).create_entity("Hero").unwrap();
        let turn = |app: &mut EditorApp, degrees: f32| {
            scene(app, scene_id)
                .get_entity_mut(hero)
                .unwrap()
                .set_or_create_attribute("rotation", AttributeValue::Float(degrees))
                .unwrap();
        };
        turn(&mut app, 0.0);
        app.gui_state.select_entity(scene_id, hero);
        app.gui_state.show_timeline = true;
        // (A window is drawn from its second frame, sized in the first)
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(
            app.timeline.preview(&app.gui_state).is_none(),
            "no clip yet"
        );

        // New Clip makes the file, which the hero plays
        let output = click_label(&mut app, &ctx, &output, "New Clip", left);
        let file = project.join("assets").join("animations").join("hero.anim");
        assert!(file.exists());
        let clip_attribute = scene(&mut app, scene_id)
            .get_entity(hero)
            .unwrap()
            .get_string("clip")
            .map(str::to_string);
        assert_eq!(
            clip_attribute.as_deref(),
            Some("assets/animations/hero.anim")
        );

        // A track of its rotation, keyed now at 0; then turned and keyed at
        // half a second
        click_label(&mut app, &ctx, &output, "Add Track", left);
        app.timeline.time = 0.5;
        turn(&mut app, 90.0);
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "Key", left);
        let clip = AnimationClip::load(&file).unwrap();
        assert_eq!(clip.tracks.len(), 1);
        assert_eq!(clip.tracks[0].attribute, "rotation");
        let keys: Vec<(f32, KeyValue)> = clip.tracks[0]
            .keys
            .iter()
            .map(|key| (key.time, key.value.clone()))
            .collect();
        assert_eq!(
            keys,
            vec![(0.0, KeyValue::Number(0.0)), (0.5, KeyValue::Number(90.0))]
        );
        // The viewport shows the hero at the playhead
        assert!(app.timeline.preview(&app.gui_state).is_some());

        // A longer clip's ruler has each whole second (regression: the
        // ticks' time was added up, and missed 3 and 4)
        std::fs::write(
            project.join("assets").join("animations").join("long.anim"),
            r#"{"length": 4, "tracks": [], "events": []}"#,
        )
        .unwrap();
        scene(&mut app, scene_id)
            .get_entity_mut(hero)
            .unwrap()
            .set_or_create_attribute(
                "clip",
                AttributeValue::String("assets/animations/long.anim".into()),
            )
            .unwrap();
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        for second in ["0.0", "1.0", "2.0", "3.0", "4.0"] {
            assert!(
                label_rect(&output, second).is_some(),
                "{} on the ruler",
                second
            );
        }
    }

    #[test]
    fn test_the_animator_window_makes_and_edits_state_machines() {
        use rust_2d_game_engine::animation::Animator;

        let (_guard, ctx, mut app, project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let animations = project.join("assets").join("animations");
        std::fs::create_dir_all(&animations).unwrap();
        std::fs::write(
            animations.join("walk.anim"),
            r#"{"length": 1, "looping": true, "tracks": []}"#,
        )
        .unwrap();
        // A hero playing the walk, selected, with the Animator window open
        let scene_id = app
            .gui_state
            .scene_manager
            .as_ref()
            .unwrap()
            .active_scene
            .unwrap();
        let hero = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let hero = scene.create_entity("Hero").unwrap();
            scene
                .get_entity_mut(hero)
                .unwrap()
                .set_or_create_attribute(
                    "clip",
                    AttributeValue::String("assets/animations/walk.anim".into()),
                )
                .unwrap();
            hero
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, hero);
        app.gui_state.show_animator = true;
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);

        // New Animator makes the file: a state playing the hero's clip
        click_label(&mut app, &ctx, &output, "New Animator", left);
        let file = animations.join("hero.animator");
        let animator = Animator::load(&file).unwrap();
        assert_eq!(animator.start, "idle");
        assert_eq!(animator.states[0].clip, "assets/animations/walk.anim");
        let attribute = app
            .gui_state
            .scene_manager
            .as_ref()
            .unwrap()
            .get_scene(scene_id)
            .unwrap()
            .get_entity(hero)
            .unwrap()
            .get_string("animator")
            .map(str::to_string);
        assert_eq!(
            attribute.as_deref(),
            Some("assets/animations/hero.animator")
        );
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(
            label_rect(&output, "idle").is_some(),
            "its box on the graph"
        );

        // Another state, and a transition from it back to idle
        let output = click_label(&mut app, &ctx, &output, "Add State", left);
        let output = click_label(&mut app, &ctx, &output, "Add Transition", left);
        let animator = Animator::load(&file).unwrap();
        let names: Vec<&str> = animator
            .states
            .iter()
            .map(|state| state.name.as_str())
            .collect();
        assert_eq!(names, ["idle", "state"]);
        assert_eq!(
            (
                animator.transitions[0].from.as_str(),
                animator.transitions[0].to.as_str()
            ),
            ("state", "idle")
        );
        // Its conditions, typed one a line: saved once they read
        let hint = label_rect(&output, "When (one condition a line, all must hold: grounded, !grounded, speed > 10, mode == run):")
            .expect("the transition's editor");
        click_at(
            &mut app,
            &ctx,
            egui::pos2(hint.center().x, hint.bottom() + 20.0),
            left,
        );
        frame_with(&mut app, &ctx, vec![egui::Event::Text("speed >".into())]);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(
            Animator::load(&file).unwrap().transitions[0]
                .when
                .is_empty()
        );
        assert!(
            label_rect(&output, "\"speed >\": no value to compare with after >").is_some(),
            "the problem shows"
        );
        frame_with(&mut app, &ctx, vec![egui::Event::Text(" 10".into())]);
        assert_eq!(
            Animator::load(&file).unwrap().transitions[0].when,
            ["speed > 10"]
        );

        // Playing, the state the hero is in shows. (The game reads the
        // animator by its full path here: project-relative paths resolve
        // against the process's open project, which tests running at the
        // same time change)
        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().unwrap();
        app.game_runtime
            .set_entity_attribute(
                hero,
                "animator",
                AttributeValue::String(file.to_string_lossy().into_owned()),
            )
            .unwrap();
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "Playing: idle").is_some());
        app.game_runtime.reset();
    }

    #[test]
    fn test_the_inspector_gives_entities_atlases_and_their_frames() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let images = project.join("assets").join("images");
        image::RgbaImage::new(48, 16)
            .save(images.join("hero.png"))
            .unwrap();
        std::fs::write(
            images.join("hero.json"),
            r#"{"frames": {
                "stand": {"frame": {"x": 0, "y": 0, "w": 16, "h": 16}},
                "step": {"frame": {"x": 16, "y": 0, "w": 16, "h": 16}},
                "hop": {"frame": {"x": 32, "y": 0, "w": 12, "h": 14},
                    "spriteSourceSize": {"x": 2, "y": 2, "w": 12, "h": 14},
                    "sourceSize": {"w": 16, "h": 16}}
            }, "meta": {"image": "hero.png", "frameTags": [{"name": "walk", "from": 0, "to": 1}]}}"#,
        )
        .unwrap();
        // A hero given the "Atlas sprite" preset's attributes, selected
        let scene_id = app
            .gui_state
            .scene_manager
            .as_ref()
            .unwrap()
            .active_scene
            .unwrap();
        let hero = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let hero = scene.create_entity("hero").unwrap();
            let entity = scene.get_entity_mut(hero).unwrap();
            let preset = rust_2d_game_engine::scene::attribute_presets()
                .into_iter()
                .find(|preset| preset.name == "Atlas sprite")
                .unwrap();
            entity.apply_preset(&preset);
            hero
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, hero);
        let entity = |app: &EditorApp| {
            app.gui_state
                .scene_manager
                .as_ref()
                .unwrap()
                .get_scene(scene_id)
                .unwrap()
                .get_entity(hero)
                .unwrap()
                .clone()
        };
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);

        // The atlas chosen from the project's: the entity shows its image
        let output = click_label(&mut app, &ctx, &output, "Choose an atlas…", left);
        click_label(&mut app, &ctx, &output, "assets/images/hero.json", left);
        let chosen = entity(&app);
        assert_eq!(chosen.get_string("atlas"), Some("assets/images/hero.json"));
        assert_eq!(chosen.images, [images.join("hero.png")]);

        // A click on a frame shows it; on a tag, plays it
        let output = frame_with(&mut app, &ctx, vec![]);
        let summary = label_rect(&output, "3 frames; showing stand").expect("the frames");
        let third = egui::pos2(summary.left() + 20.0 + 2.0 * 42.0, summary.bottom() + 26.0);
        let output = click_at(&mut app, &ctx, third, left);
        assert_eq!(entity(&app).get_float("frame"), Some(2.0));
        assert!(label_rect(&output, "3 frames; showing hop").is_some());
        click_label(&mut app, &ctx, &output, "walk", left);
        assert_eq!(entity(&app).get_string("animation"), Some("walk"));
    }

    /// The editor drawn offscreen with egui-wgpu (scene view, Animation
    /// window, the game playing with the Debugger, the script editor),
    /// saved as PNG files to look at:
    /// `SCREENSHOT_DIR=... cargo test -p rust-2d-game-editor screenshots -- --ignored`.
    /// Needs a GPU (a software one does).
    #[test]
    #[ignore = "draws screenshots on a GPU, run by hand"]
    fn screenshots() {
        use rust_2d_game_engine::render::offscreen::Offscreen;

        let Some(dir) = std::env::var_os("SCREENSHOT_DIR").map(PathBuf::from) else {
            eprintln!("Set SCREENSHOT_DIR to where the screenshots go");
            return;
        };
        let Some(mut offscreen) = Offscreen::new() else {
            eprintln!("No GPU adapter");
            return;
        };
        // Every frame is drawn, from the first: each one's textures build
        // on the last's
        fn draw(
            offscreen: &mut Offscreen,
            ctx: &egui::Context,
            app: &mut EditorApp,
            events: Vec<egui::Event>,
        ) -> (egui::FullOutput, image::RgbaImage) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.frame(ui));
            let image = offscreen.draw(ctx, output.clone(), [1280, 720]);
            // (Taken in by the drawing, through its copy)
            output.textures_delta.clear();
            (output, image)
        }
        fn click(
            offscreen: &mut Offscreen,
            ctx: &egui::Context,
            app: &mut EditorApp,
            output: &egui::FullOutput,
            text: &str,
        ) -> egui::FullOutput {
            let pos = label_rect(output, text)
                .unwrap_or_else(|| panic!("no label {:?} on screen", text))
                .center();
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(offscreen, ctx, app, vec![egui::Event::PointerMoved(pos)]);
            draw(offscreen, ctx, app, vec![press(true)]);
            draw(offscreen, ctx, app, vec![press(false)]);
            draw(offscreen, ctx, app, vec![]).0
        }
        let ctx = egui::Context::default();
        let mut app = EditorApp::new(&ctx);
        app.set_gpu(Some(offscreen.target()));
        let mut shoot =
            |app: &mut EditorApp, events: Vec<egui::Event>| draw(&mut offscreen, &ctx, app, events);
        shoot(&mut app, vec![]);
        let _guard = tempfile::Builder::new()
            .prefix("rust2d_screenshots_")
            .tempdir()
            .unwrap();
        let project = _guard.path().join("demo");
        let loaded = crate::project::create_project(&project).expect("create project");
        app.gui_state.open_project(loaded);
        shoot(&mut app, vec![]);

        // A lit scene: boxes, a lamp, a glow, the camera's ambient light
        let images = project.join("assets").join("images");
        let paint = |name: &str, color: [u8; 4]| {
            let path = images.join(format!("{}.png", name));
            image::RgbaImage::from_fn(32, 32, |x, y| {
                let edge = x == 0 || y == 0 || x == 31 || y == 31;
                image::Rgba(if edge { [255, 255, 255, 255] } else { color })
            })
            .save(&path)
            .unwrap();
            path
        };
        let (scene_id, hero) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let camera = scene.default_camera.unwrap();
            scene
                .get_entity_mut(camera)
                .unwrap()
                .set_or_create_attribute("ambient_light", AttributeValue::String("#303848".into()))
                .unwrap();
            let mut place = |name: &str, color: [u8; 4], at: (f32, f32)| {
                let id = scene.create_entity(name).unwrap();
                let entity = scene.get_entity_mut(id).unwrap();
                entity.add_image(paint(name, color)).unwrap();
                entity.set_position(at.0, at.1, 0.0).unwrap();
                entity
                    .set_or_create_attribute("scale", AttributeValue::Vector2(3.0, 3.0))
                    .unwrap();
                id
            };
            let hero = place("hero", [70, 130, 220, 255], (300.0, 300.0));
            place("crate", [160, 110, 60, 255], (520.0, 330.0));
            let lamp = place("lamp", [250, 220, 120, 255], (420.0, 180.0));
            let glow = place("glow", [255, 140, 40, 255], (640.0, 220.0));
            for (id, name, value) in [
                (lamp, "light_radius", AttributeValue::Float(260.0)),
                (
                    lamp,
                    "light_color",
                    AttributeValue::String("#ffe0a0".into()),
                ),
                (glow, "blend", AttributeValue::String("add".into())),
                (glow, "light_radius", AttributeValue::Float(140.0)),
                (
                    glow,
                    "light_color",
                    AttributeValue::String("#ff8040".into()),
                ),
                (hero, "rotation", AttributeValue::Float(0.0)),
            ] {
                scene
                    .get_entity_mut(id)
                    .unwrap()
                    .set_or_create_attribute(name, value)
                    .unwrap();
            }
            (scene_id, hero)
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, hero);
        for _ in 0..3 {
            shoot(&mut app, vec![]);
        }
        let (_, image) = shoot(&mut app, vec![]);
        image.save(dir.join("editor_scene.png")).unwrap();

        // The Animation window: a clip for the hero, a key of its turn
        app.gui_state.show_timeline = true;
        shoot(&mut app, vec![]);
        let (output, _) = shoot(&mut app, vec![]);
        let output = click(&mut offscreen, &ctx, &mut app, &output, "New Clip");
        click(&mut offscreen, &ctx, &mut app, &output, "Add Track");
        let mut shoot =
            |app: &mut EditorApp, events: Vec<egui::Event>| draw(&mut offscreen, &ctx, app, events);
        app.timeline.time = 0.5;
        for _ in 0..3 {
            shoot(&mut app, vec![]);
        }
        let (_, image) = shoot(&mut app, vec![]);
        image.save(dir.join("editor_animation.png")).unwrap();
        app.gui_state.show_timeline = false;

        // The Animator window: the hero's states, a transition selected
        std::fs::write(
            project
                .join("assets")
                .join("animations")
                .join("hero.animator"),
            r#"{"start": "idle",
                "states": [
                    {"name": "idle", "clip": "assets/animations/hero.anim"},
                    {"name": "run", "clip": "assets/animations/hero.anim", "speed": 2},
                    {"name": "hurt", "clip": "assets/animations/hero.anim", "loop": false}
                ],
                "transitions": [
                    {"from": "idle", "to": "run", "when": ["speed > 10"], "blend": 0.2},
                    {"from": "run", "to": "idle", "when": ["speed <= 10"], "blend": 0.2},
                    {"from": "*", "to": "hurt", "when": ["hurt"], "consume": true},
                    {"from": "hurt", "to": "idle", "at_end": true}
                ]}"#,
        )
        .unwrap();
        {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            scene
                .get_entity_mut(hero)
                .unwrap()
                .set_or_create_attribute(
                    "animator",
                    AttributeValue::String("assets/animations/hero.animator".into()),
                )
                .unwrap();
        }
        app.gui_state.commit_change();
        app.gui_state.show_animator = true;
        for _ in 0..3 {
            shoot(&mut app, vec![]);
        }
        let (output, _) = shoot(&mut app, vec![]);
        // A click on the run state's box: its settings show
        let on_box = label_rect(&output, "run")
            .expect("the run state's box")
            .center();
        let press = |pressed| egui::Event::PointerButton {
            pos: on_box,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        shoot(&mut app, vec![egui::Event::PointerMoved(on_box)]);
        shoot(&mut app, vec![press(true)]);
        shoot(&mut app, vec![press(false)]);
        for _ in 0..30 {
            shoot(&mut app, vec![]);
        }
        let (_, image) = shoot(&mut app, vec![]);
        image.save(dir.join("editor_animator.png")).unwrap();
        app.gui_state.show_animator = false;

        // The crate as an atlas sprite: its frames in the inspector
        let atlas_image = project.join("assets").join("images").join("crates.png");
        image::RgbaImage::from_fn(96, 32, |x, y| {
            let hue = [[200, 120, 60], [90, 160, 220], [120, 200, 90]][(x / 32) as usize];
            let edge = x % 32 == 0 || y == 0 || x % 32 == 31 || y == 31;
            image::Rgba(if edge {
                [40, 30, 20, 255]
            } else {
                [hue[0], hue[1], hue[2], 255]
            })
        })
        .save(&atlas_image)
        .unwrap();
        let atlas = project.join("assets").join("images").join("crates.json");
        std::fs::write(
            &atlas,
            r#"{"frames": [
                {"filename": "wood", "frame": {"x": 0, "y": 0, "w": 32, "h": 32}},
                {"filename": "ice", "frame": {"x": 32, "y": 0, "w": 32, "h": 32}},
                {"filename": "moss", "frame": {"x": 64, "y": 0, "w": 32, "h": 32}}
            ], "meta": {"image": "crates.png", "frameTags": [{"name": "shimmer", "from": 0, "to": 2}]}}"#,
        )
        .unwrap();
        let crate_id = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let id = scene
                .entities
                .values()
                .find(|entity| entity.name == "crate")
                .unwrap()
                .id;
            let entity = scene.get_entity_mut(id).unwrap();
            crate::project::use_atlas(entity, &atlas, &project).unwrap();
            entity
                .set_or_create_attribute("frame", AttributeValue::Integer(1))
                .unwrap();
            id
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, crate_id);
        for _ in 0..4 {
            shoot(&mut app, vec![]);
        }
        let (_, image) = shoot(&mut app, vec![]);
        image.save(dir.join("editor_atlas.png")).unwrap();

        // UI elements in the camera frame: a panel with a title, a button
        // (selected), a bar
        let button = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let presets = rust_2d_game_engine::scene::attribute_presets();
            let preset = |name: &str| presets.iter().find(|preset| preset.name == name).unwrap();
            let mut element =
                |kind: &str, name: &str, at: (f32, f32), parent: Option<uuid::Uuid>| {
                    let id = scene.create_entity(name).unwrap();
                    let entity = scene.get_entity_mut(id).unwrap();
                    entity.apply_preset(preset(kind));
                    entity.set_position(at.0, at.1, 5.0).unwrap();
                    entity.parent = parent;
                    id
                };
            let panel = element("Panel", "menu", (40.0, 40.0), None);
            let title = element("Label", "title", (20.0, 16.0), Some(panel));
            let button = element("Button", "start", (70.0, 80.0), Some(panel));
            let bar = element("Bar", "health", (60.0, 150.0), Some(panel));
            for (id, name, value) in [
                (title, "text", AttributeValue::String("Main menu".into())),
                (button, "text", AttributeValue::String("Start".into())),
                (bar, "text", AttributeValue::String("75%".into())),
                (bar, "text_size", AttributeValue::Float(14.0)),
            ] {
                scene
                    .get_entity_mut(id)
                    .unwrap()
                    .set_or_create_attribute(name, value)
                    .unwrap();
            }
            button
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, button);
        {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let frame =
                rust_2d_game_engine::render::camera_frame(manager.get_scene(scene_id).unwrap())
                    .unwrap();
            app.render_engine.camera.position =
                (frame.world_min.0 - 20.0, frame.world_min.1 - 20.0);
        }
        for _ in 0..4 {
            shoot(&mut app, vec![]);
        }
        let (_, image) = shoot(&mut app, vec![]);
        image.save(dir.join("editor_ui.png")).unwrap();

        // The game playing, with the Debugger's profiler
        app.gui_state.show_debugger = true;
        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().unwrap();
        for _ in 0..30 {
            shoot(&mut app, vec![]);
        }
        let (_, image) = shoot(&mut app, vec![]);
        image.save(dir.join("editor_playing.png")).unwrap();
        app.game_runtime.reset();
        app.gui_state.show_debugger = false;

        // The script editor, a breakpoint on line 2
        let script = project.join("assets").join("scripts").join("hero.lua");
        std::fs::write(
            &script,
            "function update(scene_id, entity_id)\n    local x = get_attribute(scene_id, entity_id, \"x\")\n    set_attribute(scene_id, entity_id, \"x\", x + 1)\nend\n",
        )
        .unwrap();
        app.open_script(script.clone());
        app.gui_state.breakpoints.insert((script, 2));
        for _ in 0..3 {
            shoot(&mut app, vec![]);
        }
        let (_, image) = shoot(&mut app, vec![]);
        image.save(dir.join("editor_script.png")).unwrap();
        eprintln!("Screenshots in {} ({})", dir.display(), offscreen.adapter);
    }

    #[test]
    fn test_editor_symbols_are_in_the_bundled_fonts() {
        // Every symbol the editor's labels use draws without system fonts
        // (a window's eframe adds those; minimal installs have none)
        let ctx = egui::Context::default();
        let mut app = EditorApp::new(&ctx);
        run_frames(&mut app, &ctx, 1280.0, 1);
        let symbols = "🖼…▶🖊🔗✏·🗑⏸➕✖⏹×🔎🔍📄❌⛔↺°ℹ🛠🔧🔆🔄📝📖💬🎵🎮🌙⭕⟳➖⚠☀⏺⏱⏮⏭—⏶⏷";
        let missing: String = ctx.fonts_mut(|fonts| {
            symbols
                .chars()
                .filter(|c| !fonts.has_glyph(&egui::FontId::proportional(14.0), *c))
                .collect()
        });
        assert!(missing.is_empty(), "missing from the fonts: {}", missing);
    }

    #[test]
    fn test_inspector_shows_files_relative_to_the_project() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let image = project.join("assets").join("images").join("box.png");
        image::RgbaImage::new(8, 8).save(&image).unwrap();
        let (scene_id, id) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let id = scene.create_entity("box").unwrap();
            scene.get_entity_mut(id).unwrap().add_image(image).unwrap();
            (scene_id, id)
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, id);
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "assets/images/box.png").is_some());
    }

    #[test]
    fn test_presets_context_and_grid_menus() {
        let (_guard, ctx, mut app, _project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let (scene_id, zone) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let zone = manager
                .get_scene_mut(scene_id)
                .unwrap()
                .create_entity("zone")
                .unwrap();
            (scene_id, zone)
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, zone);
        let entity = |app: &EditorApp, id| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            manager
                .get_scene(scene_id)
                .unwrap()
                .get_entity(id)
                .unwrap()
                .clone()
        };

        // Inspector: Add Feature > Physics > Trigger zone
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "Add Feature", left);
        let output = hover_label(&mut app, &ctx, &output, "Physics");
        click_label(&mut app, &ctx, &output, "Trigger zone", left);
        let zone_entity = entity(&app, zone);
        assert_eq!(zone_entity.get_bool("is_sensor"), Some(true));
        assert_eq!(zone_entity.get_bool("has_collision"), Some(true));
        assert!(app.gui_state.undo_stack.can_undo(), "an undo step");

        // Hierarchy: right-click > Duplicate
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(
            &mut app,
            &ctx,
            &output,
            "🖼 zone",
            egui::PointerButton::Secondary,
        );
        click_label(&mut app, &ctx, &output, "Duplicate", left);
        assert_eq!(positions(&app, scene_id, "zone").len(), 2);

        // View > Grid > 16 px
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "View", left);
        let output = hover_label(&mut app, &ctx, &output, "Grid");
        click_label(&mut app, &ctx, &output, "16 px", left);
        assert_eq!(app.gui_state.grid_size, 16.0);
    }

    #[test]
    fn test_breakpoints_set_in_the_script_editor_pause_the_game() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let script = project.join("assets").join("scripts").join("counter.lua");
        std::fs::write(
            &script,
            "function update(scene_id, entity_id)\n    script_state.state.n = (script_state.state.n or 0) + 1\nend\n",
        )
        .unwrap();
        {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_active_scene_mut().unwrap();
            let id = scene.create_entity("counter").unwrap();
            scene
                .get_entity_mut(id)
                .unwrap()
                .set_script(script.clone())
                .unwrap();
        }

        // The script open in the editor: a click on line 2's number
        app.open_script(script.clone());
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "2", left);
        assert!(app.gui_state.breakpoints.contains(&(script.clone(), 2)));

        // Played, the game pauses after a frame reaching it, and the
        // Debugger shows where
        app.show_editor = false;
        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().unwrap();
        run_frames(&mut app, &ctx, 1280.0, 3);
        assert_eq!(app.game_runtime.get_state(), RuntimeState::Paused);
        assert_eq!(app.game_runtime.breakpoint().map(|hit| hit.line), Some(2));
        assert!(app.gui_state.show_debugger);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "⏸ Paused at counter.lua:2").is_some());

        // Without the breakpoint, Resume plays on
        app.gui_state.breakpoints.clear();
        click_label(&mut app, &ctx, &output, "▶ Resume", left);
        run_frames(&mut app, &ctx, 1280.0, 2);
        assert_eq!(app.game_runtime.get_state(), RuntimeState::Playing);
        app.game_runtime.reset();
    }

    #[test]
    fn test_the_debugger_profiles_the_game_and_shows_its_entities() {
        let (_guard, ctx, mut app, _project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let crate_id = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_active_scene_mut().unwrap();
            scene.create_entity("crate").unwrap()
        };
        app.gui_state.show_debugger = true;
        // (A window is drawn from its second frame, sized in the first)
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "Play the game to see how long its frames take.").is_some());

        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().unwrap();
        run_frames(&mut app, &ctx, 1280.0, 3);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(
            label_rect(&output, "scripts").is_some(),
            "the frame's parts"
        );
        // Scripts timed while asked
        let output = click_label(&mut app, &ctx, &output, "Time each script file", left);

        // The game's entities, live: one picked, its x set
        let output = click_label(&mut app, &ctx, &output, "🔎 Entities", left);
        let output = click_label(&mut app, &ctx, &output, "crate", left);
        assert!(label_rect(&output, "x").is_some(), "its attributes");
        app.game_runtime
            .set_entity_attribute(crate_id, "x", AttributeValue::Float(12.0))
            .unwrap();
        frame_with(&mut app, &ctx, vec![]);
        let x = app
            .game_runtime
            .get_scene_manager()
            .get_active_scene()
            .unwrap()
            .get_entity(crate_id)
            .unwrap()
            .get_x();
        assert_eq!(x, 12.0);
        // Closed, scripts aren't timed any more
        app.gui_state.show_debugger = false;
        frame_with(&mut app, &ctx, vec![]);
        app.game_runtime.tick(1.0 / 60.0);
        assert!(app.game_runtime.profile().scripts().is_empty());
        app.game_runtime.reset();
    }

    #[test]
    fn test_playtests_save_into_the_project_until_cleared() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let script = project.join("assets").join("scripts").join("saver.lua");
        std::fs::write(
            &script,
            r#"function update(scene_id, entity_id) save_data("best", 7) end"#,
        )
        .unwrap();
        {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_active_scene_mut().unwrap();
            let id = scene.create_entity("saver").unwrap();
            scene
                .get_entity_mut(id)
                .unwrap()
                .set_script(script)
                .unwrap();
        }
        app.sync_scene_manager_to_runtime();
        app.game_runtime.run().unwrap();
        run_frames(&mut app, &ctx, 1280.0, 2);
        app.game_runtime.reset();

        let save = editor_save_file(&project);
        assert_eq!(save, project.join("saves").join("save.json"));
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&save).unwrap()).unwrap();
        assert_eq!(saved["best"], 7);

        // Project > Clear Save Data
        app.gui_state.clear_save_data_requested = true;
        run_frames(&mut app, &ctx, 1280.0, 1);
        assert!(!save.exists());
    }

    #[test]
    fn test_entities_are_hidden_set_aside_and_tagged_in_the_inspector() {
        let (_guard, ctx, mut app, _project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let (scene_id, door) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let door = manager
                .get_scene_mut(scene_id)
                .unwrap()
                .create_entity("door")
                .unwrap();
            (scene_id, door)
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, door);
        let entity = |app: &EditorApp| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let scene = manager.get_scene(scene_id).unwrap();
            scene.get_entity(door).unwrap().clone()
        };

        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "Visible", left);
        click_label(&mut app, &ctx, &output, "Active", left);
        let (visible, active) = (entity(&app).visible, entity(&app).active);
        assert!(!visible && !active, "both unchecked");

        // Tags, typed separated by commas, each once
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "enemy, flying", left);
        frame_with(
            &mut app,
            &ctx,
            vec![egui::Event::Text("door, locked ,, door".to_string())],
        );
        frame_with(&mut app, &ctx, vec![]);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        assert_eq!(entity(&app).tags, ["door", "locked"]);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(
            label_rect(&output, "door, locked").is_some(),
            "shown tidied"
        );

        // Undone in one step each, the field following
        app.gui_state.undo();
        app.gui_state.select_entity(scene_id, door);
        assert!(entity(&app).tags.is_empty());
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(
            label_rect(&output, "enemy, flying").is_some(),
            "the hint again"
        );
        app.gui_state.undo();
        app.gui_state.select_entity(scene_id, door);
        assert!(!entity(&app).visible && entity(&app).active);

        // An invalid tag is refused, saying why
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "enemy, flying", left);
        frame_with(&mut app, &ctx, vec![egui::Event::Text("x".repeat(70))]);
        frame_with(&mut app, &ctx, vec![]);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(entity(&app).tags.is_empty());
        assert!(label_rect(&output, "tags are at most 64 characters long").is_some());
    }

    #[test]
    fn test_entities_are_put_under_others_in_the_scene_tree() {
        let (_guard, ctx, mut app, _project) = app_with_project();
        let (scene_id, body, hat) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let body = scene.create_entity("body").unwrap();
            let hat = scene.create_entity("hat").unwrap();
            scene
                .get_entity_mut(body)
                .unwrap()
                .set_position(100.0, 100.0, 0.0)
                .unwrap();
            scene
                .get_entity_mut(hat)
                .unwrap()
                .set_position(40.0, 60.0, 0.0)
                .unwrap();
            (scene_id, body, hat)
        };
        app.gui_state.commit_change();
        let scene = |app: &EditorApp| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            manager.get_scene(scene_id).unwrap().clone()
        };
        let drag_label = |app: &mut EditorApp, from: &str, onto: egui::Pos2| {
            let output = frame_with(app, &ctx, vec![]);
            let from = label_rect(&output, from).expect("on screen").center();
            drag(app, &ctx, from, onto - from, egui::Modifiers::NONE);
        };

        // Dropped on the body: under it, where it was in the world
        let output = frame_with(&mut app, &ctx, vec![]);
        let body_label = label_rect(&output, "🖼 body").unwrap();
        drag_label(&mut app, "🖼 hat", body_label.center());
        let now = scene(&app);
        assert_eq!(now.get_entity(hat).unwrap().parent, Some(body));
        let world = now.world_transform(hat).unwrap();
        assert_eq!((world.x, world.y), (40.0, 60.0));
        let hat_entity = now.get_entity(hat).unwrap();
        assert_eq!((hat_entity.get_x(), hat_entity.get_y()), (-60.0, -40.0));
        // Shown under it, indented further than a top-level entity without
        // anything under it (the arrow that opens the body takes the indent)
        let output = frame_with(&mut app, &ctx, vec![]);
        let (body_label, hat_label, camera_label) = (
            label_rect(&output, "🖼 body").unwrap(),
            label_rect(&output, "🖼 hat").unwrap(),
            label_rect(&output, "🖼 main_camera").unwrap(),
        );
        assert!(
            hat_label.min.x > camera_label.min.x && hat_label.min.y > body_label.min.y,
            "body {:?}, hat {:?}, camera {:?}",
            body_label,
            hat_label,
            camera_label
        );

        // One undo step
        app.gui_state.undo();
        assert_eq!(scene(&app).get_entity(hat).unwrap().parent, None);
        app.gui_state.redo();
        assert_eq!(scene(&app).get_entity(hat).unwrap().parent, Some(body));

        // Dropped on its scene: top-level again, still there
        let output = frame_with(&mut app, &ctx, vec![]);
        let scene_label = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(shape) if shape.galley.text().ends_with("(active)") => {
                    Some(shape.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("the scene in the tree");
        drag_label(&mut app, "🖼 hat", scene_label.center());
        let now = scene(&app);
        assert_eq!(now.get_entity(hat).unwrap().parent, None);
        assert_eq!(
            (
                now.get_entity(hat).unwrap().get_x(),
                now.get_entity(hat).unwrap().get_y()
            ),
            (40.0, 60.0)
        );

        // A child made from the body's menu is where the body is
        let left = egui::PointerButton::Primary;
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(
            &mut app,
            &ctx,
            &output,
            "🖼 body",
            egui::PointerButton::Secondary,
        );
        let output = click_label(&mut app, &ctx, &output, "Add Child Entity…", left);
        assert!(label_rect(&output, "Select what to create under 'body':").is_some());
        app.scene_hierarchy.popup_manager.create_item_name = "feather".to_string();
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "Create", left);
        let now = scene(&app);
        let feather = now
            .entities
            .values()
            .find(|entity| entity.name == "feather")
            .expect("made");
        assert_eq!(feather.parent, Some(body));
        let world = now.world_transform(feather.id).unwrap();
        assert_eq!((world.x, world.y), (100.0, 100.0));

        // Copied, it's pasted top-level, where it is in the world, moved off
        // it; one undo step
        let text = app.gui_state.copy_entity(scene_id, feather.id).unwrap();
        let project = app.gui_state.project_path.clone();
        let copied = crate::clipboard::from_clipboard_text(&text, &project).unwrap();
        let copy = app
            .gui_state
            .paste_entities(scene_id, copied, true)
            .unwrap();
        let pasted = scene(&app);
        let pasted = pasted.get_entity(copy).unwrap();
        assert_eq!(pasted.parent, None);
        assert_eq!((pasted.get_x(), pasted.get_y()), (116.0, 116.0));
        app.gui_state.undo();
        assert!(scene(&app).get_entity(copy).is_err());

        // Duplicated with what's under it; deleting asks about them too
        app.gui_state.duplicate_entity(scene_id, body);
        let now = scene(&app);
        let feathers = now
            .entities
            .values()
            .filter(|e| e.name == "feather")
            .count();
        assert_eq!(feathers, 2);
        app.scene_hierarchy.popup_manager.pending_delete =
            Some(PendingDelete::Entity(scene_id, body, "body".to_string()));
        // (A new window is drawn from its second frame)
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "Delete entity 'body' and the entity under it?").is_some());
        let output = click_label(&mut app, &ctx, &output, "Delete", left);
        drop(output);
        let now = scene(&app);
        assert!(now.get_entity(body).is_err() && now.get_entity(feather_id(&now)).is_ok());
        assert_eq!(
            now.entities
                .values()
                .filter(|e| e.name == "feather")
                .count(),
            1,
            "the original's feather went with it"
        );

        fn feather_id(scene: &rust_2d_game_engine::scene::Scene) -> uuid::Uuid {
            scene
                .entities
                .values()
                .find(|entity| entity.name == "feather")
                .unwrap()
                .id
        }
    }

    #[test]
    fn test_a_child_is_dragged_in_the_world_in_the_viewport() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let image = project.join("assets").join("images").join("box.png");
        image::RgbaImage::new(40, 40).save(&image).unwrap();
        let (scene_id, child) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let parent = scene.create_entity("cart").unwrap();
            let child = scene.create_entity("box").unwrap();
            scene
                .get_entity_mut(parent)
                .unwrap()
                .set_position(64.0, 96.0, 0.0)
                .unwrap();
            let entity = scene.get_entity_mut(child).unwrap();
            entity.set_position(64.0, 32.0, 0.0).unwrap();
            entity.add_image(image).unwrap();
            scene.attach(child, Some(parent)).unwrap();
            (scene_id, child)
        };
        app.gui_state.commit_change();
        let output = frame_with(&mut app, &ctx, vec![]);
        let sprite = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            })
            .expect("the sprite is painted where the cart takes it");
        let zoom = app.render_engine.camera.zoom;
        drag(
            &mut app,
            &ctx,
            sprite.center(),
            egui::vec2(32.0 * zoom, 64.0 * zoom),
            egui::Modifiers::NONE,
        );
        let manager = app.gui_state.scene_manager.as_ref().unwrap();
        let scene = manager.get_scene(scene_id).unwrap();
        let world = scene.world_transform(child).unwrap();
        assert_eq!((world.x, world.y), (160.0, 192.0), "snapped in the world");
        let entity = scene.get_entity(child).unwrap();
        assert_eq!(
            (entity.get_x(), entity.get_y()),
            (96.0, 96.0),
            "its own, from the cart"
        );
    }

    #[test]
    fn test_display_settings_are_edited_in_their_window() {
        let (_guard, ctx, mut app, project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let icon = project.join("assets").join("images").join("icon.png");
        image::RgbaImage::new(32, 32).save(&icon).unwrap();
        let saved = || {
            rust_2d_game_engine::project::ProjectManager::load_project(&project)
                .unwrap()
                .display
        };
        assert!(saved().is_default());

        // Project > Display Settings…
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "Project", left);
        let output = click_label(&mut app, &ctx, &output, "Display Settings…", left);

        // A size of its own, starting from the camera frame's
        let output = click_label(&mut app, &ctx, &output, "Given", left);
        let frame = {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let scene = manager.get_active_scene().unwrap();
            rust_2d_game_engine::render::camera_frame(scene)
                .unwrap()
                .world_size
        };
        assert_eq!(saved().window_size, Some((frame.0 as u32, frame.1 as u32)));

        // An icon among the project's images, and pixel art
        let output = click_label(&mut app, &ctx, &output, "None", left);
        let output = click_label(&mut app, &ctx, &output, "assets/images/icon.png", left);
        click_label(&mut app, &ctx, &output, "Pixel art", left);
        let display = saved();
        assert_eq!(display.icon.as_deref(), Some("assets/images/icon.png"));
        assert!(display.pixel_art);
        // The editor draws images as the game will
        frame_with(&mut app, &ctx, vec![]);
        assert!(app.render_engine.pixel_art());

        // Back to the camera frame's size
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "The camera frame's", left);
        assert_eq!(saved().window_size, None);
    }

    #[test]
    fn test_input_actions_are_edited_in_their_window() {
        use rust_2d_game_engine::input::{GamepadButton, InputActions, InputBinding};

        let (_guard, ctx, mut app, project) = app_with_project();
        let left = egui::PointerButton::Primary;
        let actions = |app: &EditorApp| {
            let metadata = app.gui_state.project_metadata.as_ref().unwrap();
            metadata.input_actions.clone()
        };
        let saved = || {
            rust_2d_game_engine::project::ProjectManager::load_project(&project)
                .unwrap()
                .input_actions
        };
        let dash = |app: &EditorApp| actions(app).bindings("dash").map(<[_]>::to_vec);
        // The last "+ Add", "✏" or "🗑" belongs to the last action
        let last = |output: &egui::FullOutput, text: &str| {
            shape_rects(output, text).last().expect(text).0.center()
        };
        assert_eq!(
            actions(&app),
            InputActions::defaults(),
            "new projects have some"
        );
        assert_eq!(saved(), InputActions::defaults());

        // Project > Input Actions…
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "Project", left);
        let output = click_label(&mut app, &ctx, &output, "Input Actions…", left);
        assert!(
            label_rect(&output, "left").is_some(),
            "the actions are listed"
        );
        assert_eq!(
            label_rect(&output, crate::panels::input_actions::NO_GAMEPADS_NOTE).is_some(),
            !rust_2d_game_engine::input::GAMEPADS_BUILT_IN,
            "said only by builds without gamepads"
        );

        // A new action, named in the field at the bottom
        click_label(&mut app, &ctx, &output, "new action, e.g. jump", left);
        frame_with(&mut app, &ctx, vec![egui::Event::Text("dash".to_string())]);
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "Add action", left);
        assert_eq!(dash(&app), Some(Vec::new()));
        // The list scrolls to the new action
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "dash").is_some());
        assert_eq!(saved(), actions(&app), "saved right away");

        // Bound to a key pressed for it. Delete is taken for the binding
        // only: the selected entity isn't deleted too.
        let manager = app.gui_state.scene_manager.as_ref().unwrap();
        let scene = manager.get_active_scene().unwrap();
        let entity = *scene.entities.keys().next().unwrap();
        app.gui_state.select_entity(scene.id, entity);
        let output = click_at(&mut app, &ctx, last(&output, "+ Add"), left);
        let output = click_label(&mut app, &ctx, &output, "Press a key…", left);
        assert!(label_rect(&output, "Cancel").is_some(), "waiting for a key");
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Delete, egui::Modifiers::NONE)],
        );
        assert_eq!(dash(&app), Some(vec![InputBinding::Key(egui::Key::Delete)]));
        assert!(app.scene_hierarchy.popup_manager.pending_delete.is_none());

        // ...and to a gamepad button, from the menu
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_at(&mut app, &ctx, last(&output, "+ Add"), left);
        let output = hover_label(&mut app, &ctx, &output, "Gamepad button");
        let output = click_label(&mut app, &ctx, &output, "Gamepad B", left);
        let b = InputBinding::GamepadButton {
            button: GamepadButton::East,
            pad: None,
        };
        assert_eq!(
            dash(&app),
            Some(vec![InputBinding::Key(egui::Key::Delete), b])
        );

        // A binding goes with a click on it
        let output = click_label(&mut app, &ctx, &output, "Delete  ✖", left);
        assert_eq!(dash(&app), Some(vec![b]));

        // Renamed, keeping its place; a name that's taken is refused
        click_at(&mut app, &ctx, last(&output, "✏"), left);
        let backspace = key_press(egui::Key::Backspace, egui::Modifiers::NONE);
        frame_with(&mut app, &ctx, vec![backspace; 4]);
        frame_with(
            &mut app,
            &ctx,
            vec![egui::Event::Text("sprint".to_string())],
        );
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        let names: Vec<String> = actions(&app)
            .iter()
            .map(|(name, _)| name.to_string())
            .collect();
        assert_eq!(names.last().map(String::as_str), Some("sprint"));
        assert_eq!(actions(&app).bindings("sprint"), Some(&[b][..]));
        click_at(&mut app, &ctx, last(&output, "✏"), left);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Backspace, egui::Modifiers::NONE); 6],
        );
        frame_with(&mut app, &ctx, vec![egui::Event::Text("jump".to_string())]);
        frame_with(&mut app, &ctx, vec![]);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(
            label_rect(&output, "there's already an action named \"jump\"").is_some(),
            "the refusal is shown"
        );
        assert!(actions(&app).bindings("sprint").is_some());

        // Removed
        click_at(&mut app, &ctx, last(&output, "🗑"), left);
        assert_eq!(actions(&app), InputActions::defaults());
        assert_eq!(saved(), InputActions::defaults());

        // An action with a stick has a threshold, typed into its field
        let output = frame_with(&mut app, &ctx, vec![]);
        let threshold = shape_rects(&output, "0.50")
            .first()
            .expect("a threshold on screen")
            .0
            .center();
        click_at(&mut app, &ctx, threshold, left);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Backspace, egui::Modifiers::NONE); 4],
        );
        frame_with(&mut app, &ctx, vec![egui::Event::Text("0.7".to_string())]);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        frame_with(&mut app, &ctx, vec![]);
        let raised: Vec<String> = actions(&app)
            .iter()
            .map(|(name, _)| name.to_string())
            .filter(|name| actions(&app).threshold(name) == Some(0.7))
            .collect();
        assert_eq!(raised.len(), 1, "one action's threshold: {:?}", raised);
        assert_eq!(saved(), actions(&app));
    }

    #[test]
    fn test_tilemaps_are_created_and_painted() {
        use crate::state::{SelectedItem, TileBrush};

        let (_guard, ctx, mut app, project) = app_with_project();
        // A tileset of two 32 x 32 tiles
        let tileset = project.join("assets").join("images").join("tiles.png");
        image::RgbaImage::new(64, 32).save(&tileset).unwrap();
        let scene_id = app
            .gui_state
            .scene_manager
            .as_ref()
            .unwrap()
            .active_scene
            .unwrap();
        app.gui_state.select_scene(scene_id);
        let left = egui::PointerButton::Primary;

        // Create > Tilemap
        let popup = &mut app.scene_hierarchy.popup_manager;
        popup.create_popup_active = true;
        popup.create_item_name = "ground".to_string();
        // A new window is laid out invisibly in its first frame
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "Tilemap", left);
        click_label(&mut app, &ctx, &output, "Create", left);
        let SelectedItem::Entity(_, ground) = app.gui_state.selected_item else {
            panic!("the new tilemap is selected");
        };
        let entity = |app: &EditorApp| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            manager
                .get_scene(scene_id)
                .unwrap()
                .get_entity(ground)
                .unwrap()
                .clone()
        };
        assert!(entity(&app).tilemap.is_some());
        assert_eq!(entity(&app).get_bool("has_collision"), Some(true), "solid");

        // Paint mode needs a tileset: tiles without one would be invisible
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "🖊 Paint", left);
        assert!(!app.gui_state.painting_tiles, "no tileset yet");

        // Inspector: pick the tileset, turn on paint mode
        let output = click_label(&mut app, &ctx, &output, "Choose an image…", left);
        let output = click_label(&mut app, &ctx, &output, "tiles.png", left);
        assert_eq!(entity(&app).tilemap.unwrap().tileset, tileset);
        click_label(&mut app, &ctx, &output, "🖊 Paint", left);
        assert!(app.gui_state.painting_tiles);
        assert_eq!(app.gui_state.tile_brush, TileBrush::Tile(0));
        // A brush from a larger tileset becomes one of this one's tiles
        app.gui_state.tile_brush = TileBrush::Tile(99);

        // Drag across five cells of row 0; the hint shows where the view is
        let output = frame_with(&mut app, &ctx, vec![]);
        assert_eq!(app.gui_state.tile_brush, TileBrush::Tile(0));
        let hint =
            label_rect(&output, "🖊 Painting 'ground' · Esc to stop").expect("the paint hint");
        let view_origin = hint.min - egui::vec2(8.0, 36.0);
        let camera = app.render_engine.camera;
        let on_screen = |x: f32, y: f32| {
            let (sx, sy) = camera.world_to_screen((x, y));
            view_origin + egui::vec2(sx, sy)
        };
        let undo_steps = app.gui_state.undo_stack.can_undo();
        let from = on_screen(16.0, 16.0);
        drag(
            &mut app,
            &ctx,
            from,
            on_screen(144.0, 16.0) - from,
            egui::Modifiers::NONE,
        );
        let map = entity(&app).tilemap.unwrap();
        assert_eq!(
            map.tiles().collect::<Vec<_>>(),
            (0..5).map(|column| ((column, 0), 0)).collect::<Vec<_>>()
        );
        assert!(undo_steps && app.gui_state.undo_stack.can_undo());

        // The brush's tile can be made a slope, then a one-way platform
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "Solid", left);
        click_label(&mut app, &ctx, &output, "Slope up to the right", left);
        assert_eq!(
            entity(&app).tilemap.unwrap().tile_collision(0),
            rust_2d_game_engine::scene::TileCollision::SlopeUpRight
        );
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(&mut app, &ctx, &output, "Slope up to the right", left);
        click_label(&mut app, &ctx, &output, "One-way platform", left);
        assert_eq!(
            entity(&app).tilemap.unwrap().tile_collision(0),
            rust_2d_game_engine::scene::TileCollision::OneWay
        );

        // ...and animated, its frames typed like a sprite animation's. Each
        // step is checked, so a failure says which one went wrong.
        let output = frame_with(&mut app, &ctx, vec![]);
        let hint = shape_rects(&output, "frames, e.g. 5,9");
        click_label(&mut app, &ctx, &output, "frames, e.g. 5,9", left);
        assert!(
            ctx.memory(|m| m.focused()).is_some(),
            "the frames field has the focus; its hint (rect, clip) {:?}, top layer there {:?}, \
             brush {:?}",
            hint,
            hint.first()
                .and_then(|(rect, _)| ctx.layer_id_at(rect.center())),
            app.gui_state.tile_brush
        );
        frame_with(&mut app, &ctx, vec![egui::Event::Text("0,1".to_string())]);
        // (The field shows new text from the next frame on)
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(
            label_rect(&output, "0,1").is_some(),
            "the frames are typed; focused {:?}",
            ctx.memory(|m| m.focused())
        );
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        let map = entity(&app).tilemap.unwrap();
        let animation = map.tile_animation(0).unwrap_or_else(|| {
            panic!(
                "tile 0 animated; brush {:?}, animated tiles {:?}, focused {:?}",
                app.gui_state.tile_brush,
                map.tile_animations().collect::<Vec<_>>(),
                ctx.memory(|m| m.focused())
            )
        });
        assert_eq!((animation.frames(), animation.fps()), (&[0, 1][..], 4.0));

        // The eraser clears cells
        app.gui_state.tile_brush = TileBrush::Eraser;
        let from = on_screen(48.0, 16.0);
        drag(
            &mut app,
            &ctx,
            from,
            on_screen(80.0, 16.0) - from,
            egui::Modifiers::NONE,
        );
        assert_eq!(entity(&app).tilemap.unwrap().tile_count(), 3);

        // One undo step per stroke
        app.gui_state.undo();
        app.gui_state.select_entity(scene_id, ground);
        assert_eq!(entity(&app).tilemap.unwrap().tile_count(), 5);

        // R: a rectangle, filled once it's dragged out, in one undo step
        app.gui_state.tile_brush = TileBrush::Tile(0);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::R, egui::Modifiers::NONE)],
        );
        assert_eq!(app.gui_state.tile_tool, crate::state::TileTool::Rectangle);
        // Tiles are 32 x 32: from cell (1, 2) to cell (3, 3)
        let from = on_screen(48.0, 80.0);
        drag(
            &mut app,
            &ctx,
            from,
            on_screen(112.0, 112.0) - from,
            egui::Modifiers::NONE,
        );
        let map = entity(&app).tilemap.unwrap();
        assert_eq!(map.tile_count(), 11, "row 0's five and 3 x 2 more");
        assert!(
            (1..=3).all(|column| map.get(column, 2) == Some(0) && map.get(column, 3) == Some(0))
        );
        app.gui_state.undo();
        app.gui_state.select_entity(scene_id, ground);
        assert_eq!(entity(&app).tilemap.unwrap().tile_count(), 5);
        app.gui_state.redo();
        app.gui_state.select_entity(scene_id, ground);

        // F: the empty cells around the rectangle, within the tiles' bounds
        // (columns 0 to 4, rows 0 to 3), are one region
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::F, egui::Modifiers::NONE)],
        );
        assert_eq!(app.gui_state.tile_tool, crate::state::TileTool::Fill);
        click_at(&mut app, &ctx, on_screen(16.0, 48.0), left);
        assert_eq!(entity(&app).tilemap.unwrap().tile_count(), 20);
        app.gui_state.undo();
        app.gui_state.select_entity(scene_id, ground);
        assert_eq!(entity(&app).tilemap.unwrap().tile_count(), 11);
        // (Back to row 0's five, as the rest of the test expects)
        app.gui_state.undo();
        app.gui_state.select_entity(scene_id, ground);
        assert_eq!(entity(&app).tilemap.unwrap().tile_count(), 5);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::B, egui::Modifiers::NONE)],
        );
        assert_eq!(app.gui_state.tile_tool, crate::state::TileTool::Brush);

        // Esc ends paint mode
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(!app.gui_state.painting_tiles);

        // With paint mode on but the tilemap not selected, dragging it moves
        // it, even once the drag has selected it
        app.gui_state.tile_brush = TileBrush::Tile(1);
        app.gui_state.painting_tiles = true;
        app.gui_state.clear_selection();
        let from = on_screen(16.0, 16.0);
        drag(
            &mut app,
            &ctx,
            from,
            on_screen(16.0, 80.0) - from,
            egui::Modifiers::NONE,
        );
        assert!(matches!(
            app.gui_state.selected_item,
            SelectedItem::Entity(_, id) if id == ground
        ));
        assert_eq!((entity(&app).get_x(), entity(&app).get_y()), (0.0, 64.0));
        assert_eq!(entity(&app).tilemap.unwrap().tile_count(), 5, "not painted");
        // The next drag paints, into row 1 of the moved map
        let from = on_screen(16.0, 112.0);
        drag(
            &mut app,
            &ctx,
            from,
            on_screen(48.0, 112.0) - from,
            egui::Modifiers::NONE,
        );
        let map = entity(&app).tilemap.unwrap();
        assert_eq!(
            (map.get(0, 1), map.get(1, 1), map.tile_count()),
            (Some(1), Some(1), 7)
        );

        // A tilemap without a tileset isn't painted, even in paint mode
        {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let entity = scene.get_entity_mut(ground).unwrap();
            entity.tilemap.as_mut().unwrap().tileset = std::path::PathBuf::new();
        }
        let from = on_screen(16.0, 144.0);
        drag(
            &mut app,
            &ctx,
            from,
            on_screen(48.0, 144.0) - from,
            egui::Modifiers::NONE,
        );
        assert_eq!(entity(&app).tilemap.unwrap().tile_count(), 7);
    }

    /// What [`app_painting_a_tilemap`] makes: the project's folder, the
    /// context, the editor, the scene, the tilemap, and where a world
    /// position is on screen.
    type PaintingApp = (
        tempfile::TempDir,
        egui::Context,
        EditorApp,
        uuid::Uuid,
        uuid::Uuid,
        Box<dyn Fn(f32, f32) -> egui::Pos2>,
    );

    /// A project with a tilemap "ground" of 32 x 32 tiles from a tileset of
    /// 4 x 2 tiles, selected, in paint mode.
    fn app_painting_a_tilemap() -> PaintingApp {
        let (guard, ctx, mut app, project) = app_with_project();
        let tileset = project.join("assets").join("images").join("tiles.png");
        image::RgbaImage::new(128, 64).save(&tileset).unwrap();
        let (scene_id, ground) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let id = scene.create_entity("ground").unwrap();
            scene.get_entity_mut(id).unwrap().tilemap = Some(Box::new(
                rust_2d_game_engine::scene::Tilemap::new(tileset, (32, 32)),
            ));
            (scene_id, id)
        };
        app.gui_state.commit_change();
        app.gui_state.select_entity(scene_id, ground);
        app.gui_state.painting_tiles = true;
        frame_with(&mut app, &ctx, vec![]);
        let output = frame_with(&mut app, &ctx, vec![]);
        let hint =
            label_rect(&output, "🖊 Painting 'ground' · Esc to stop").expect("the paint hint");
        let view_origin = hint.min - egui::vec2(8.0, 36.0);
        let camera = app.render_engine.camera;
        let on_screen = Box::new(move |x: f32, y: f32| {
            let (sx, sy) = camera.world_to_screen((x, y));
            view_origin + egui::vec2(sx, sy)
        });
        (guard, ctx, app, scene_id, ground, on_screen)
    }

    /// The tilemap of an entity.
    fn tilemap_of(
        app: &EditorApp,
        scene_id: uuid::Uuid,
        id: uuid::Uuid,
    ) -> rust_2d_game_engine::scene::Tilemap {
        let manager = app.gui_state.scene_manager.as_ref().unwrap();
        let scene = manager.get_scene(scene_id).unwrap();
        *scene.get_entity(id).unwrap().tilemap.clone().unwrap()
    }

    #[test]
    fn test_tiles_are_painted_as_stamps_and_lines() {
        use crate::state::{TileBrush, TileStamp, TileTool};

        let (_guard, ctx, mut app, scene_id, ground, on_screen) = app_painting_a_tilemap();
        let left = egui::PointerButton::Primary;
        // Dragging across tiles 1 to 6 in the palette (tiles 1, 2 over 5,
        // 6) makes them a stamp
        let tile = |app: &EditorApp, number| app.inspector.palette_tile_rect(number).unwrap();
        let (from, to) = (tile(&app, 1).center(), tile(&app, 6).center());
        drag(&mut app, &ctx, from, to - from, egui::Modifiers::NONE);
        assert_eq!(
            app.gui_state.tile_brush,
            TileBrush::Stamp(TileStamp {
                first: 1,
                size: (2, 2),
                tileset_columns: 4
            })
        );

        // A click puts the stamp down whole, from the cell clicked
        click_at(&mut app, &ctx, on_screen(48.0, 48.0), left);
        let map = tilemap_of(&app, scene_id, ground);
        assert_eq!(
            map.tiles().collect::<Vec<_>>(),
            vec![((1, 1), 1), ((2, 1), 2), ((1, 2), 5), ((2, 2), 6)]
        );
        // Dragged along a row, its copies go side by side
        let from = on_screen(16.0, 144.0);
        drag(
            &mut app,
            &ctx,
            from,
            on_screen(112.0, 144.0) - from,
            egui::Modifiers::NONE,
        );
        let map = tilemap_of(&app, scene_id, ground);
        let row = |map: &rust_2d_game_engine::scene::Tilemap, row| {
            (0..5)
                .map(|column| map.get(column, row))
                .collect::<Vec<_>>()
        };
        assert_eq!(row(&map, 4), vec![Some(1), Some(2), Some(1), Some(2), None]);
        assert_eq!(row(&map, 5), vec![Some(5), Some(6), Some(5), Some(6), None]);

        // A click on a tile makes it the brush again
        let third_tile = tile(&app, 3).center();
        click_at(&mut app, &ctx, third_tile, left);
        assert_eq!(app.gui_state.tile_brush, TileBrush::Tile(3));

        // L: a line, painted once it's dragged out, in one undo step
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::L, egui::Modifiers::NONE)],
        );
        assert_eq!(app.gui_state.tile_tool, TileTool::Line);
        let before = tilemap_of(&app, scene_id, ground).tile_count();
        let from = on_screen(16.0, 272.0);
        drag(
            &mut app,
            &ctx,
            from,
            on_screen(144.0, 336.0) - from,
            egui::Modifiers::NONE,
        );
        let map = tilemap_of(&app, scene_id, ground);
        let line: Vec<(i32, i32)> = map
            .tiles()
            .filter(|(_, tile)| *tile == 3)
            .map(|(cell, _)| cell)
            .collect();
        assert_eq!(line, vec![(0, 8), (1, 9), (2, 9), (3, 10), (4, 10)]);
        app.gui_state.undo();
        app.gui_state.select_entity(scene_id, ground);
        assert_eq!(tilemap_of(&app, scene_id, ground).tile_count(), before);
    }

    #[test]
    fn test_terrains_are_set_up_and_painted() {
        use crate::state::TileBrush;
        use rust_2d_game_engine::scene::{TerrainTile, TileNeighbors};

        let (_guard, ctx, mut app, scene_id, ground, on_screen) = app_painting_a_tilemap();
        let left = egui::PointerButton::Primary;
        let terrains = |app: &EditorApp| tilemap_of(app, scene_id, ground).terrains().to_vec();

        // A new terrain is the brush, its tiles edited in the palette
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "➕ Terrain", left);
        assert_eq!(terrains(&app).len(), 1);
        assert_eq!(app.gui_state.tile_brush, TileBrush::Terrain(0));
        // Tile 2's middle: it's the terrain's, on its own. Tile 3's middle,
        // left and right: it goes on to the left and the right.
        let tile = |app: &EditorApp, number| app.inspector.palette_tile_rect(number).unwrap();
        let lone = tile(&app, 2).center();
        click_at(&mut app, &ctx, lone, left);
        let middle = tile(&app, 3);
        let third = middle.width() / 3.0;
        for pos in [
            middle.center(),
            middle.center() - egui::vec2(third, 0.0),
            middle.center() + egui::vec2(third, 0.0),
        ] {
            click_at(&mut app, &ctx, pos, left);
        }
        let terrain = terrains(&app)[0].clone();
        assert_eq!(
            terrain.tile(2),
            Some(TerrainTile::Fits(TileNeighbors::NONE))
        );
        assert_eq!(
            terrain.tile(3),
            Some(TerrainTile::Fits(
                TileNeighbors::LEFT.with(TileNeighbors::RIGHT)
            ))
        );
        // Clicking a middle again makes the tile join the terrain, once
        // more takes it out
        let first = tile(&app, 1).center();
        click_at(&mut app, &ctx, first, left);
        click_at(&mut app, &ctx, first, left);
        assert_eq!(terrains(&app)[0].tile(1), Some(TerrainTile::Joins));
        click_at(&mut app, &ctx, first, left);
        assert_eq!(terrains(&app)[0].tile(1), None);

        // Renamed
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "✏", left);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::A, egui::Modifiers::COMMAND)],
        );
        frame_with(&mut app, &ctx, vec![egui::Event::Text("dirt".to_string())]);
        frame_with(
            &mut app,
            &ctx,
            vec![key_press(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        assert_eq!(terrains(&app)[0].name(), "dirt");

        // Painted along a row: the middles go on to their neighbors, the
        // ends (with no tile of their own) are lone tiles
        let from = on_screen(16.0, 80.0);
        drag(
            &mut app,
            &ctx,
            from,
            on_screen(112.0, 80.0) - from,
            egui::Modifiers::NONE,
        );
        let row = |app: &EditorApp| {
            let map = tilemap_of(app, scene_id, ground);
            (0..4).map(|column| map.get(column, 2)).collect::<Vec<_>>()
        };
        assert_eq!(row(&app), vec![Some(2), Some(3), Some(3), Some(2)]);

        // The terrain eraser digs a cell out: the one left alone becomes a
        // lone tile
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "Terrain eraser", left);
        assert_eq!(app.gui_state.tile_brush, TileBrush::TerrainEraser);
        click_at(&mut app, &ctx, on_screen(48.0, 80.0), left);
        assert_eq!(row(&app), vec![Some(2), None, Some(3), Some(2)]);

        // Removed: the cells keep their tiles, the brush is a tile again
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "🗑", left);
        assert!(terrains(&app).is_empty());
        assert_eq!(app.gui_state.tile_brush, TileBrush::Tile(0));
        assert_eq!(row(&app), vec![Some(2), None, Some(3), Some(2)]);
    }

    #[test]
    fn test_prefab_instances_follow_their_template() {
        use rust_2d_game_engine::scene::AttributeValue;

        let (_guard, ctx, mut app, _project) = app_with_project();
        let left = egui::PointerButton::Primary;
        // A "prefabs" scene with an enemy, its speed 100
        let (main, prefabs, enemy) = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let main = manager.active_scene.unwrap();
            let prefabs = manager.create_scene("prefabs").unwrap();
            let scene = manager.get_scene_mut(prefabs).unwrap();
            let enemy = scene.create_entity("enemy").unwrap();
            scene
                .get_entity_mut(enemy)
                .unwrap()
                .set_or_create_attribute("speed", AttributeValue::Float(100.0))
                .unwrap();
            (main, prefabs, enemy)
        };
        app.gui_state.commit_change();
        let main_name = app
            .gui_state
            .scene_manager
            .as_ref()
            .unwrap()
            .get_scene(main)
            .unwrap()
            .name
            .clone();
        let speed = |app: &EditorApp, scene: uuid::Uuid, id: uuid::Uuid| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let entity = manager.get_scene(scene).unwrap().get_entity(id).unwrap();
            entity.get_float("speed").unwrap()
        };

        // Copied, then pasted as an instance from the scene's menu
        app.gui_state.copy_entity(prefabs, enemy).unwrap();
        let output = frame_with(&mut app, &ctx, vec![]);
        let output = click_label(
            &mut app,
            &ctx,
            &output,
            &format!("{} (active)", main_name),
            egui::PointerButton::Secondary,
        );
        let output = click_label(&mut app, &ctx, &output, "Paste as Instance", left);
        let crate::state::SelectedItem::Entity(scene, instance) = app.gui_state.selected_item
        else {
            panic!("the instance is selected");
        };
        assert_eq!(scene, main);
        drop(output);
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "🔗 Instance of 'enemy' (prefabs)").is_some());
        assert!(
            label_rect(&output, "🖼 🔗 enemy").is_some(),
            "marked in the tree"
        );

        // The template changes: the instance follows
        {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let entity = manager
                .get_scene_mut(prefabs)
                .unwrap()
                .get_entity_mut(enemy)
                .unwrap();
            entity
                .set_or_create_attribute("speed", AttributeValue::Float(150.0))
                .unwrap();
        }
        app.gui_state.commit_change();
        assert_eq!(speed(&app, main, instance), 150.0);

        // Changed on the instance, it's listed; ↺ follows the template again
        {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let entity = manager
                .get_scene_mut(main)
                .unwrap()
                .get_entity_mut(instance)
                .unwrap();
            entity
                .set_or_create_attribute("speed", AttributeValue::Float(400.0))
                .unwrap();
        }
        app.gui_state.commit_change();
        let output = frame_with(&mut app, &ctx, vec![]);
        assert!(label_rect(&output, "Changed here:").is_some());
        click_label(&mut app, &ctx, &output, "↺", left);
        assert_eq!(speed(&app, main, instance), 150.0);

        // Unlinked, it's ordinary entities; undone, an instance again
        let output = frame_with(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, &output, "Unlink", left);
        let link = |app: &EditorApp| {
            let manager = app.gui_state.scene_manager.as_ref().unwrap();
            let entity = manager
                .get_scene(main)
                .unwrap()
                .get_entity(instance)
                .unwrap();
            entity.prefab.is_some()
        };
        assert!(!link(&app));
        app.gui_state.undo();
        assert!(link(&app));
        // ...still following: the undo isn't taken for its own change
        {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let entity = manager
                .get_scene_mut(prefabs)
                .unwrap()
                .get_entity_mut(enemy)
                .unwrap();
            entity
                .set_or_create_attribute("speed", AttributeValue::Float(90.0))
                .unwrap();
        }
        app.gui_state.commit_change();
        assert_eq!(speed(&app, main, instance), 90.0);
    }

    #[test]
    fn test_joints_are_drawn_where_they_go() {
        use rust_2d_game_engine::scene::AttributeValue::{Float, String as Text};

        let (_guard, ctx, mut app, _project) = app_with_project();
        {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let id = scene.create_entity("lamp").unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            entity.set_position(200.0, 150.0, 0.0).unwrap();
            for (name, value) in [
                ("collider_width", Float(20.0)),
                ("collider_height", Float(20.0)),
                ("joint", Text("rope".to_string())),
                ("joint_to_y", Float(-100.0)),
            ] {
                entity.set_or_create_attribute(name, value).unwrap();
            }
        }
        app.gui_state.commit_change();
        // (Once the main window has faded in)
        for _ in 0..20 {
            frame_with(&mut app, &ctx, vec![]);
        }
        let output = frame_with(&mut app, &ctx, vec![]);
        let ends: Vec<egui::Pos2> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Circle(circle)
                    if circle.fill == rust_2d_game_engine::render::JOINT_OUTLINE_COLOR =>
                {
                    Some(circle.center)
                }
                _ => None,
            })
            .collect();
        assert_eq!(ends.len(), 2, "the rope's two ends");
        // The lamp's middle, and 100 above it
        let camera = app.render_engine.camera;
        let lamp = camera.world_to_screen((210.0, 160.0));
        let hook = camera.world_to_screen((210.0, 60.0));
        let drawn = ends[0] - ends[1];
        assert!(
            (drawn.x - (lamp.0 - hook.0)).abs() < 0.5 && (drawn.y - (lamp.1 - hook.1)).abs() < 0.5,
            "{:?}",
            ends
        );
    }

    #[test]
    fn test_particle_emitters_have_a_marker_and_preview_when_selected() {
        use crate::state::SelectedItem;
        use rust_2d_game_engine::scene::attribute_presets;

        let (_guard, ctx, mut app, _project) = app_with_project();
        let emitter = {
            let manager = app.gui_state.scene_manager.as_mut().unwrap();
            let scene_id = manager.active_scene.unwrap();
            let scene = manager.get_scene_mut(scene_id).unwrap();
            let id = scene.create_entity("sparks").unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            // In front of anything else there
            entity.set_position(100.0, 100.0, 100.0).unwrap();
            let particles = attribute_presets()
                .into_iter()
                .find(|preset| preset.name == "Particles")
                .unwrap();
            entity.apply_preset(&particles);
            id
        };
        app.gui_state.commit_change();
        app.gui_state.clear_selection();

        // Not selected: only its marker shows (once the main window has
        // faded in)
        for _ in 0..20 {
            frame_with(&mut app, &ctx, vec![]);
        }
        let output = frame_with(&mut app, &ctx, vec![]);
        let marker = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Circle(circle)
                    if circle.stroke.color == viewport::EMITTER_MARKER_COLOR =>
                {
                    Some(circle.center)
                }
                _ => None,
            })
            .expect("the emitter's marker");
        for _ in 0..10 {
            frame_with(&mut app, &ctx, vec![]);
        }
        assert_eq!(app.render_engine.particle_count(), 0);

        // Clicking the marker selects the emitter, which previews its
        // particles
        click_at(&mut app, &ctx, marker, egui::PointerButton::Primary);
        assert!(matches!(
            app.gui_state.selected_item,
            SelectedItem::Entity(_, id) if id == emitter
        ));
        for _ in 0..10 {
            frame_with(&mut app, &ctx, vec![]);
        }
        assert!(app.render_engine.particle_count() > 0);

        // Deselected, they fade away
        app.gui_state.clear_selection();
        for _ in 0..90 {
            frame_with(&mut app, &ctx, vec![]);
        }
        assert_eq!(app.render_engine.particle_count(), 0);
    }
}

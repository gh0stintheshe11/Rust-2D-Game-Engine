use crate::project::{NewFileKind, create_new};
use crate::state::{GuiState, SelectedItem};
use eframe::egui;
use rust_2d_game_engine::logger::LOGGER;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How often the cached file tree is refreshed from disk. Imports, builds
/// and external edits show up after at most this delay (or immediately via
/// the refresh button).
const TREE_REFRESH_INTERVAL: Duration = Duration::from_secs(2);

/// An asset file dragged from the files panel: dropped on an entity, it's
/// attached to it; on the viewport, an image becomes a sprite there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedAsset(pub PathBuf);

struct FileNode {
    path: PathBuf,
    name: String,
    children: Vec<FileNode>, // populated for directories; sorted dirs-first
    is_dir: bool,
}

pub struct FileSystem {
    search_query: String,
    selected_file: Option<PathBuf>,
    show_search: bool,
    // Cached tree so we don't walk the project directory every frame
    cached_tree: Option<FileNode>,
    cached_root: PathBuf,
    last_scan: Option<Instant>,
    // File deletion awaiting confirmation
    pending_delete: Option<PathBuf>,
    // A new file or folder being named
    pending_new: Option<NewFileDialog>,
}

/// A new script, data file or folder being named (see
/// [`FileSystem::show_new_dialog`]).
struct NewFileDialog {
    kind: NewFileKind,
    /// Where it goes
    folder: PathBuf,
    name: String,
    /// Why the name was refused
    error: String,
    /// Whether the name field has had the keyboard
    focused: bool,
}

impl Default for FileSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl FileSystem {
    pub fn new() -> Self {
        Self {
            search_query: String::new(),
            selected_file: None,
            show_search: false,
            cached_tree: None,
            cached_root: PathBuf::new(),
            last_scan: None,
            pending_delete: None,
            pending_new: None,
        }
    }

    /// Ask for the name of a new file or folder of `kind` in `folder`.
    fn start_new(&mut self, kind: NewFileKind, folder: PathBuf) {
        self.pending_new = Some(NewFileDialog {
            kind,
            folder,
            name: String::new(),
            error: String::new(),
            focused: false,
        });
    }

    /// The items making a new file or folder in `folder` (each kind's
    /// default folder with `None`), for a menu.
    fn new_file_items(&mut self, ui: &mut egui::Ui, folder: Option<&Path>, project: &Path) {
        for kind in NewFileKind::ALL {
            let target = folder.map_or_else(|| kind.default_folder(project), Path::to_path_buf);
            let place = crate::project::relative(&target, project).unwrap_or_default();
            if ui
                .button(kind.label())
                .on_hover_text(format!("In {}/", place))
                .clicked()
            {
                self.start_new(kind, target);
                ui.close();
            }
        }
    }

    /// Drop the cached tree; it is rebuilt on the next frame.
    pub fn refresh(&mut self) {
        self.cached_tree = None;
        self.last_scan = None;
    }

    /// Forget everything tied to the open project.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn show(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, gui_state: &mut GuiState) {
        // Always show header with integrated search
        egui::Frame {
            inner_margin: egui::Margin::ZERO,
            outer_margin: egui::Margin {
                left: 2,
                right: 6,
                top: 6,
                bottom: 0,
            },
            corner_radius: egui::CornerRadius::ZERO,
            shadow: eframe::epaint::Shadow::NONE,
            fill: egui::Color32::TRANSPARENT,
            stroke: egui::Stroke::NONE,
        }
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Files");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if gui_state.project_open {
                        let project = gui_state.project_path.clone();
                        ui.menu_button("➕", |ui| {
                            self.new_file_items(ui, None, Path::new(&project));
                        })
                        .response
                        .on_hover_text("New script, data file or folder");
                    }
                    if ui.button("🔍").clicked() {
                        self.show_search = !self.show_search;
                        if !self.show_search {
                            self.search_query.clear();
                        }
                    }
                    if ui.button("⟳").on_hover_text("Refresh file tree").clicked() {
                        self.refresh();
                    }

                    if self.show_search {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.search_query)
                                .desired_width(150.0)
                                .hint_text("Search files..."),
                        );
                    }
                });
            });
            ui.separator();
        });

        // File tree in scrollable area with margin
        egui::Frame {
            inner_margin: egui::Margin::ZERO,
            outer_margin: egui::Margin {
                left: 2,
                right: 2,
                top: 0,
                bottom: 2,
            },
            corner_radius: egui::CornerRadius::ZERO,
            shadow: eframe::epaint::Shadow::NONE,
            fill: egui::Color32::TRANSPARENT,
            stroke: egui::Stroke::NONE,
        }
        .show(ui, |ui| {
            if !gui_state.project_open {
                ui.label("No project opened.");
                return;
            }

            self.ensure_tree(&gui_state.project_path.clone());

            let Some(root) = self.cached_tree.take() else {
                ui.label("Failed to read project directory.");
                return;
            };

            egui::ScrollArea::both()
                .auto_shrink([false; 2])
                .show(ui, |ui| {
                    self.render_children(ui, &root, 0, gui_state);
                });

            if self.cached_tree.is_none() && self.last_scan.is_some() {
                // Put the tree back unless a refresh was requested
                self.cached_tree = Some(root);
            }
        });

        // Modal confirmation for deletions
        self.show_delete_confirmation(ctx, gui_state);
        self.show_new_dialog(ctx, gui_state);
    }

    /// (Re)build the cached tree when the project changed, the cache was
    /// invalidated, or the refresh interval elapsed.
    fn ensure_tree(&mut self, project_path: &Path) {
        let stale = self.cached_root != project_path
            || self.cached_tree.is_none()
            || self
                .last_scan
                .is_none_or(|t| t.elapsed() >= TREE_REFRESH_INTERVAL);

        if stale {
            self.cached_tree = Self::scan_dir(project_path, project_path);
            self.cached_root = project_path.to_path_buf();
            self.last_scan = Some(Instant::now());
        }
    }

    fn scan_dir(path: &Path, project_root: &Path) -> Option<FileNode> {
        let entries = fs::read_dir(path).ok()?;

        let mut children: Vec<FileNode> = Vec::new();
        for entry in entries.filter_map(|e| e.ok()) {
            let entry_path = entry.path();

            // Skip build output and version control data
            if path == project_root
                && (entry.file_name() == "target" || entry.file_name() == ".git")
            {
                continue;
            }

            // `file_type` doesn't follow symlinks: a linked folder shows up
            // as a file, so the tree can't loop or reach outside the project
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            if is_dir {
                if let Some(dir_node) = Self::scan_dir(&entry_path, project_root) {
                    children.push(dir_node);
                }
            } else {
                children.push(FileNode {
                    name: entry_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    path: entry_path,
                    children: Vec::new(),
                    is_dir: false,
                });
            }
        }

        // Directories first, each group sorted by name
        children.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));

        Some(FileNode {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_path_buf(),
            children,
            is_dir: true,
        })
    }

    fn render_children(
        &mut self,
        ui: &mut egui::Ui,
        node: &FileNode,
        depth: usize,
        gui_state: &mut GuiState,
    ) {
        let search_query = self.search_query.to_lowercase();
        let is_filtering = !search_query.is_empty();

        for child in &node.children {
            if child.is_dir {
                let response = egui::CollapsingHeader::new(child.name.clone())
                    .default_open(true)
                    .show(ui, |ui| {
                        self.render_children(ui, child, depth + 1, gui_state);
                    });
                // A new file or folder in it
                let project = gui_state.project_path.clone();
                response.header_response.context_menu(|ui| {
                    self.new_file_items(ui, Some(&child.path), Path::new(&project));
                });
            } else {
                // Apply search filter to files only
                if is_filtering && !child.name.to_lowercase().contains(&search_query) {
                    continue;
                }

                self.render_file_row(ui, child, depth, gui_state);
            }
        }
    }

    fn render_file_row(
        &mut self,
        ui: &mut egui::Ui,
        file: &FileNode,
        depth: usize,
        gui_state: &mut GuiState,
    ) {
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 4.0);

            let selected = self.selected_file.as_ref() == Some(&file.path);
            let mut response = ui.selectable_label(selected, file.name.clone());
            // Assets can be dragged onto entities and the viewport
            if crate::project::AssetType::of(&file.path).is_some() {
                response = response.interact(egui::Sense::drag());
                response.dnd_set_drag_payload(DraggedAsset(file.path.clone()));
            }

            if response.clicked() {
                self.selected_file = Some(file.path.clone());
                gui_state.selected_item = SelectedItem::File(file.path.clone());
                // Scripts and data files open in the script editor
                if crate::app::TextKind::of(&file.path).is_some() {
                    gui_state.open_script_request = Some(file.path.clone());
                }
            }

            response.context_menu(|ui| {
                if ui.button("Delete").clicked() {
                    self.pending_delete = Some(file.path.clone());
                    ui.close();
                }
            });
        });
    }

    /// The window naming a new file or folder: made from its template
    /// when the name is good, then selected, and a script or data file
    /// opened in the script editor.
    fn show_new_dialog(&mut self, ctx: &egui::Context, gui_state: &mut GuiState) {
        let Some(dialog) = &mut self.pending_new else {
            return;
        };
        let project = PathBuf::from(&gui_state.project_path);
        let place = crate::project::relative(&dialog.folder, &project).unwrap_or_default();
        let (mut create, mut close) = (false, false);
        egui::Window::new(dialog.kind.label().trim_end_matches('…'))
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(format!("A new {} in {}/:", dialog.kind.noun(), place));
                let hint = match dialog.kind {
                    NewFileKind::Script => "enemy",
                    NewFileKind::DataFile => "levels",
                    NewFileKind::Folder => "enemies",
                };
                let field = ui.add(
                    egui::TextEdit::singleline(&mut dialog.name)
                        .hint_text(hint)
                        .desired_width(240.0),
                );
                if !dialog.focused {
                    field.request_focus();
                    dialog.focused = true;
                }
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    create = true;
                }
                if !dialog.error.is_empty() {
                    ui.colored_label(egui::Color32::RED, &dialog.error);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Create").clicked() {
                        create = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if create {
            match create_new(dialog.kind, &dialog.folder, &dialog.name) {
                Ok(path) => {
                    let shown = crate::project::relative(&path, &project).unwrap_or_default();
                    LOGGER.info(format!("Created {}", shown));
                    if dialog.kind != NewFileKind::Folder {
                        self.selected_file = Some(path.clone());
                        gui_state.selected_item = SelectedItem::File(path.clone());
                        gui_state.open_script_request = Some(path);
                    }
                    self.refresh();
                    close = true;
                }
                Err(error) => dialog.error = error,
            }
        }
        if close {
            self.pending_new = None;
        }
    }

    /// Modal confirmation for a pending file deletion.
    fn show_delete_confirmation(&mut self, ctx: &egui::Context, gui_state: &mut GuiState) {
        let Some(path) = self.pending_delete.clone() else {
            return;
        };

        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let users = entities_using(gui_state, &path);
        let mut close = false;
        egui::Window::new("Confirm Delete File")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(format!(
                    "Delete file '{}' from disk? This cannot be undone.",
                    name
                ));
                if !users.is_empty() {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        format!("Still used by: {}", users.join(", ")),
                    );
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() {
                        if let Err(err) = fs::remove_file(&path) {
                            LOGGER.error(format!("Failed to delete file: {}", err));
                        } else {
                            LOGGER.info(format!("Deleted file: {}", name));
                            gui_state.deleted_file = Some(path.clone());
                            self.refresh();
                            if matches!(&gui_state.selected_item,
                                SelectedItem::File(selected_path)
                                if selected_path == &path)
                            {
                                gui_state.selected_item = SelectedItem::None;
                            }
                            if self.selected_file.as_ref() == Some(&path) {
                                self.selected_file = None;
                            }
                        }
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });

        if close {
            self.pending_delete = None;
        }
    }
}

/// Names of the entities (in any scene) that reference `path` as an image,
/// sound or script.
fn entities_using(gui_state: &GuiState, path: &Path) -> Vec<String> {
    let Some(scene_manager) = &gui_state.scene_manager else {
        return Vec::new();
    };
    scene_manager
        .scenes
        .values()
        .flat_map(|scene| scene.entities.values())
        .filter(|entity| {
            entity.images.iter().any(|p| p == path)
                || entity.sounds.iter().any(|p| p == path)
                || entity.scripts.iter().any(|p| p == path)
        })
        .map(|entity| entity.name.clone())
        .collect()
}

//! The project's global scripts (Project > Global Scripts…): scripts that run
//! for the whole game, in every scene, rather than for an entity (see the
//! engine's `docs/scripting.md`). Scripts of the project are added from a
//! menu, moved up or down (their hooks run in this order) and removed;
//! changes are saved to `project.epm` at once and reach the game the next
//! time it plays.

use crate::state::GuiState;
use std::path::Path;

/// Folders of a project that hold no scripts of the game: exported games,
/// and the save data of games played in the editor.
const NOT_THE_GAMES: [&str; 2] = ["export", "saves"];

/// A change made in the window.
enum Change {
    Add(String),
    Up(usize),
    Down(usize),
    Remove(usize),
}

#[derive(Default)]
pub struct GlobalScriptsWindow {
    pub open: bool,
}

impl GlobalScriptsWindow {
    pub fn show(&mut self, ctx: &egui::Context, gui_state: &mut GuiState) {
        if !self.open {
            return;
        }
        let Some(metadata) = gui_state.project_metadata.as_ref() else {
            self.open = false;
            return;
        };
        let scripts = metadata.global_scripts.clone();
        let project = metadata.project_path.clone();
        let mut change = None;
        let mut open = true;
        egui::Window::new("Global Scripts")
            .open(&mut open)
            .collapsible(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .default_width(400.0)
            .show(ctx, |ui| {
                ui.label(
                    "Scripts that run for the whole game, in every scene, rather than for an \
                     entity: init once, on_scene_start for each scene, update every frame \
                     after the scene's scripts. Other scripts call their functions with \
                     send(\"name\", ...). Changes apply the next time the game plays.",
                );
                ui.separator();
                if scripts.is_empty() {
                    ui.weak("None yet");
                }
                for (index, script) in scripts.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(script);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                                change = Some(Change::Remove(index));
                            }
                            let last = index + 1 == scripts.len();
                            if ui
                                .add_enabled(!last, egui::Button::new("⏷").small())
                                .on_hover_text("Run after the next one")
                                .clicked()
                            {
                                change = Some(Change::Down(index));
                            }
                            if ui
                                .add_enabled(index > 0, egui::Button::new("⏶").small())
                                .on_hover_text("Run before the previous one")
                                .clicked()
                            {
                                change = Some(Change::Up(index));
                            }
                        });
                    });
                }
                ui.add_space(4.0);
                ui.menu_button("+ Add", |ui| {
                    let others: Vec<String> = project_scripts(Path::new(&project))
                        .into_iter()
                        .filter(|script| !scripts.contains(script))
                        .collect();
                    if others.is_empty() {
                        ui.weak("No other scripts in the project");
                    }
                    for script in others {
                        if ui.button(&script).clicked() {
                            change = Some(Change::Add(script));
                            ui.close();
                        }
                    }
                });
            });
        if !open {
            self.open = false;
        }
        let Some(change) = change else {
            return;
        };
        let Some(metadata) = gui_state.project_metadata.as_mut() else {
            return;
        };
        let scripts = &mut metadata.global_scripts;
        match change {
            Change::Add(script) => scripts.push(script),
            Change::Up(index) => scripts.swap(index - 1, index),
            Change::Down(index) => scripts.swap(index, index + 1),
            Change::Remove(index) => {
                scripts.remove(index);
            }
        }
        let _ = gui_state.save_project();
    }
}

/// The project's Lua scripts, project-relative with `/` between folders,
/// sorted: in any folder but hidden ones and [`NOT_THE_GAMES`].
fn project_scripts(project: &Path) -> Vec<String> {
    fn visit(folder: &Path, relative: &str, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let shown = if relative.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", relative, name)
            };
            if path.is_dir() {
                if !(relative.is_empty() && NOT_THE_GAMES.contains(&name.as_str())) {
                    visit(&path, &shown, found);
                }
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lua"))
            {
                found.push(shown);
            }
        }
    }
    let mut found = Vec::new();
    visit(project, "", &mut found);
    found.sort();
    found
}

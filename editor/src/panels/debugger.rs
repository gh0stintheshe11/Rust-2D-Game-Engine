//! The Debugger window, for the game playing in the editor: the profile of
//! its frames and scripts, its entities as they are (their attributes
//! editable while it runs), and breakpoints, with where the game paused and
//! the calls that led there.

use std::path::Path;
use std::time::Duration;

use eframe::egui;
use rust_2d_game_engine::runtime::{FrameTimes, GameRuntime, RuntimeState};
use rust_2d_game_engine::scene::{AttributeValue, Entity};
use uuid::Uuid;

use crate::state::GuiState;

/// The Debugger window's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebuggerTab {
    Profiler,
    Entities,
    Breakpoints,
}

/// Frames the profiler averages over.
const AVERAGED: usize = 60;

/// The Debugger window's state.
pub struct Debugger {
    pub tab: DebuggerTab,
    filter: String,
    selected: Option<Uuid>,
    /// Time scripts per file (on while the window shows the profiler)
    time_scripts: bool,
}

impl Default for Debugger {
    fn default() -> Self {
        Self {
            tab: DebuggerTab::Profiler,
            filter: String::new(),
            selected: None,
            time_scripts: false,
        }
    }
}

fn ms(duration: Duration) -> String {
    format!("{:.2} ms", duration.as_secs_f64() * 1000.0)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// An attribute's value, edited: the new value when it changed.
fn edit_value(ui: &mut egui::Ui, value: &AttributeValue) -> Option<AttributeValue> {
    match value {
        AttributeValue::Float(n) => {
            let mut n = *n;
            ui.add(egui::DragValue::new(&mut n).speed(0.5))
                .changed()
                .then_some(AttributeValue::Float(n))
        }
        AttributeValue::Integer(n) => {
            let mut n = *n;
            ui.add(egui::DragValue::new(&mut n))
                .changed()
                .then_some(AttributeValue::Integer(n))
        }
        AttributeValue::Boolean(b) => {
            let mut b = *b;
            ui.checkbox(&mut b, "")
                .changed()
                .then_some(AttributeValue::Boolean(b))
        }
        AttributeValue::Vector2(x, y) => {
            let (mut x, mut y) = (*x, *y);
            let changed = ui.add(egui::DragValue::new(&mut x).speed(0.5)).changed()
                | ui.add(egui::DragValue::new(&mut y).speed(0.5)).changed();
            changed.then_some(AttributeValue::Vector2(x, y))
        }
        // Each change is the game's at once: the field shows the live value
        AttributeValue::String(text) => {
            let mut text = text.clone();
            ui.add(egui::TextEdit::singleline(&mut text).desired_width(140.0))
                .changed()
                .then_some(AttributeValue::String(text))
        }
    }
}

impl Debugger {
    /// Show the window when it's open; the game is the editor's runtime.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        gui_state: &mut GuiState,
        runtime: &mut GameRuntime,
    ) {
        if !gui_state.show_debugger {
            if self.time_scripts {
                self.time_scripts = false;
                runtime.set_script_profiling(false);
            }
            return;
        }
        let mut open = true;
        egui::Window::new("Debugger")
            .open(&mut open)
            .default_size([520.0, 380.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, DebuggerTab::Profiler, "⏱ Profiler");
                    ui.selectable_value(&mut self.tab, DebuggerTab::Entities, "🔎 Entities");
                    ui.selectable_value(&mut self.tab, DebuggerTab::Breakpoints, "⛔ Breakpoints");
                });
                ui.separator();
                match self.tab {
                    DebuggerTab::Profiler => self.profiler(ui, runtime),
                    DebuggerTab::Entities => self.entities(ui, runtime),
                    DebuggerTab::Breakpoints => self.breakpoints(ui, gui_state, runtime),
                }
            });
        if !open {
            gui_state.show_debugger = false;
        }
        // Scripts are timed only while their times are shown
        let wanted = open && self.tab == DebuggerTab::Profiler && self.time_scripts;
        runtime.set_script_profiling(wanted);
        if runtime.get_state() == RuntimeState::Playing {
            ctx.request_repaint();
        }
    }

    fn profiler(&mut self, ui: &mut egui::Ui, runtime: &mut GameRuntime) {
        let profile = runtime.profile();
        let Some(last) = profile.last().copied() else {
            ui.label("Play the game to see how long its frames take.");
            return;
        };
        let average = profile.average(AVERAGED);
        ui.label(format!(
            "Frame: {} on the CPU ({} averaged over {} frames)",
            ms(last.total()),
            ms(average.total()),
            AVERAGED.min(profile.frames().len())
        ));
        // The parts, averaged: bars against the 60 fps budget
        let budget = Duration::from_secs_f64(1.0 / 60.0);
        egui::Grid::new("frame parts")
            .num_columns(3)
            .show(ui, |ui| {
                for (name, time) in average.parts() {
                    ui.label(name);
                    let fraction = (time.as_secs_f32() / budget.as_secs_f32()).clamp(0.0, 1.0);
                    ui.add(
                        egui::ProgressBar::new(fraction)
                            .desired_width(220.0)
                            .text(ms(time)),
                    );
                    ui.label(format!("last {}", ms(last_part(&last, name))));
                    ui.end_row();
                }
            });
        // The frames' times, a line over the last frames
        let height = 70.0;
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
        let scale = |time: Duration| {
            rect.bottom() - (time.as_secs_f32() / (2.0 * budget.as_secs_f32())).min(1.0) * height
        };
        let budget_y = scale(budget);
        painter.line_segment(
            [
                egui::pos2(rect.left(), budget_y),
                egui::pos2(rect.right(), budget_y),
            ],
            egui::Stroke::new(1.0, ui.visuals().warn_fg_color),
        );
        let frames: Vec<Duration> = profile.frames().map(FrameTimes::total).collect();
        let step = rect.width() / rust_2d_game_engine::runtime::PROFILE_FRAMES as f32;
        let points: Vec<egui::Pos2> = frames
            .iter()
            .enumerate()
            .map(|(index, time)| egui::pos2(rect.left() + index as f32 * step, scale(*time)))
            .collect();
        painter.add(egui::Shape::line(
            points,
            egui::Stroke::new(1.5, ui.visuals().text_color()),
        ));
        ui.weak(
            "The line is 1/60 s: a frame above it misses 60 fps (the GPU's work isn't counted).",
        );
        ui.separator();

        ui.checkbox(&mut self.time_scripts, "Time each script file")
            .on_hover_text("Costs a little in every call into a script while on");
        if self.time_scripts {
            let scripts = runtime.profile().scripts();
            if scripts.is_empty() {
                ui.weak("No script ran in the last frame.");
            }
            egui::Grid::new("script times")
                .striped(true)
                .num_columns(3)
                .show(ui, |ui| {
                    for script in scripts {
                        ui.label(file_name(&script.file))
                            .on_hover_text(script.file.display().to_string());
                        ui.label(ms(script.time));
                        ui.label(format!("{} calls", script.calls));
                        ui.end_row();
                    }
                });
        }
    }

    fn entities(&mut self, ui: &mut egui::Ui, runtime: &mut GameRuntime) {
        if runtime.get_state() == RuntimeState::Stopped {
            ui.label("Play the game to see its entities as they are.");
            return;
        }
        // What's shown, copied: the game isn't borrowed while editing it
        let (listed, selected): (Vec<(Uuid, String)>, Option<Entity>) = {
            let manager = runtime.get_scene_manager();
            let Some(scene) = manager.get_active_scene() else {
                ui.label("The game has no active scene.");
                return;
            };
            let filter = self.filter.to_lowercase();
            let listed = scene
                .entities
                .values()
                .filter(|entity| filter.is_empty() || entity.name.to_lowercase().contains(&filter))
                .take(500)
                .map(|entity| (entity.id, entity.name.clone()))
                .collect();
            let selected = self
                .selected
                .and_then(|id| scene.get_entity(id).ok().cloned());
            (listed, selected)
        };
        ui.horizontal(|ui| {
            ui.label("Find");
            ui.text_edit_singleline(&mut self.filter);
        });
        ui.columns(2, |columns| {
            egui::ScrollArea::vertical()
                .id_salt("game entities")
                .max_height(260.0)
                .show(&mut columns[0], |ui| {
                    for (id, name) in &listed {
                        if ui
                            .selectable_label(self.selected == Some(*id), name)
                            .clicked()
                        {
                            self.selected = Some(*id);
                        }
                    }
                });
            let ui = &mut columns[1];
            let Some(entity) = selected else {
                ui.weak("Select an entity: its attributes, live, editable.");
                return;
            };
            ui.strong(&entity.name);
            let mut attributes: Vec<_> = entity.attributes.values().collect();
            attributes.sort_by(|a, b| a.name.cmp(&b.name));
            egui::ScrollArea::vertical()
                .id_salt("game entity")
                .max_height(240.0)
                .show(ui, |ui| {
                    egui::Grid::new("game attributes")
                        .num_columns(2)
                        .show(ui, |ui| {
                            for attribute in attributes {
                                ui.label(&attribute.name);
                                if let Some(value) = edit_value(ui, &attribute.value)
                                    && let Err(error) = runtime.set_entity_attribute(
                                        entity.id,
                                        &attribute.name,
                                        value,
                                    )
                                {
                                    rust_2d_game_engine::logger::LOGGER.error(error);
                                }
                                ui.end_row();
                            }
                        });
                });
        });
    }

    fn breakpoints(
        &mut self,
        ui: &mut egui::Ui,
        gui_state: &mut GuiState,
        runtime: &mut GameRuntime,
    ) {
        if let Some(hit) = runtime.breakpoint().cloned() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("⏸ Paused at {}:{}", file_name(&hit.file), hit.line),
            );
            ui.horizontal(|ui| {
                if ui
                    .button("▶ Resume")
                    .on_hover_text("Play on to the next breakpoint")
                    .clicked()
                {
                    runtime.resume();
                }
                if ui
                    .button("⏭ Step Frame")
                    .on_hover_text("Play one frame")
                    .clicked()
                {
                    runtime.step();
                }
            });
            ui.label("Calls, innermost first (click to open the line):");
            for frame in &hit.stack {
                let function = frame
                    .function
                    .clone()
                    .unwrap_or_else(|| match frame.defined {
                        Some(line) => format!("function at line {}", line),
                        None => "function".to_string(),
                    });
                let place = format!(
                    "{}  {}:{}",
                    function,
                    file_name(Path::new(&frame.source)),
                    frame
                        .line
                        .map_or_else(|| "?".to_string(), |line| line.to_string())
                );
                if ui.link(place).clicked() && Path::new(&frame.source).is_file() {
                    gui_state.open_script_request = Some(frame.source.clone().into());
                    gui_state.open_script_line = frame.line;
                }
            }
            ui.weak(
                "Local variables can't be shown: the engine's Lua runs without its debug library.",
            );
            ui.separator();
        }
        if gui_state.breakpoints.is_empty() {
            ui.label(
                "No breakpoints: click a line number in the script editor, or press F9 on a line.",
            );
            return;
        }
        let mut removed = None;
        for (file, line) in &gui_state.breakpoints {
            ui.horizontal(|ui| {
                if ui.small_button("✖").on_hover_text("Remove it").clicked() {
                    removed = Some((file.clone(), *line));
                }
                if ui.link(format!("{}:{}", file_name(file), line)).clicked() {
                    gui_state.open_script_request = Some(file.clone());
                    gui_state.open_script_line = Some(*line);
                }
            });
        }
        if let Some(removed) = removed {
            gui_state.breakpoints.remove(&removed);
        }
        if ui.button("Remove All").clicked() {
            gui_state.breakpoints.clear();
        }
        ui.weak(
            "While there are breakpoints, every line scripts run is checked: games run slower.",
        );
    }
}

/// A frame part's time by its name in [`FrameTimes::parts`].
fn last_part(frame: &FrameTimes, name: &str) -> Duration {
    frame
        .parts()
        .iter()
        .find(|(part, _)| *part == name)
        .map_or(Duration::ZERO, |(_, time)| *time)
}

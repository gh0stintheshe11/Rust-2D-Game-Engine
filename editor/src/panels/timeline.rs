//! The Animation window: the selected entity's keyframe clip (its `clip`
//! attribute's file, see `rust_2d_game_engine::animation`) on a timeline:
//! tracks of keys, events, and a playhead the viewport previews the entity
//! at. Every change is saved to the clip's file at once.

use std::path::{Path, PathBuf};

use eframe::egui;
use rust_2d_game_engine::animation::{
    AnimationClip, CLIP_ATTRIBUTE, ClipEvent, EASES, KeyValue, Keyframe, STEP, Track, key_value,
};
use rust_2d_game_engine::logger::LOGGER;
use rust_2d_game_engine::scene::{AttributeValue, Scene};
use uuid::Uuid;

use crate::state::{GuiState, SelectedItem};

/// Where new clips go in a project.
pub const CLIPS_FOLDER: &str = "assets/animations";

/// Keys and events move in steps of this many seconds.
const SNAP: f32 = 0.01;

/// Height of a track's row on the timeline.
const ROW: f32 = 22.0;

/// What's selected on the timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Selection {
    /// A key: its track and its place in it
    Key(usize, usize),
    Event(usize),
}

/// The Animation window's state.
pub struct Timeline {
    /// The clip's file, and its path as the entity names it
    file: Option<(PathBuf, String)>,
    clip: AnimationClip,
    /// The playhead, in seconds
    pub time: f32,
    playing: bool,
    selected: Option<Selection>,
    new_target: String,
    new_attribute: String,
    new_event: String,
    /// Why the clip can't be shown or saved
    problem: Option<String>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            file: None,
            clip: AnimationClip::new(1.0),
            time: 0.0,
            playing: false,
            selected: None,
            new_target: String::new(),
            new_attribute: String::new(),
            new_event: "event".to_string(),
            problem: None,
        }
    }
}

/// A project-relative path (`/` separators) as a file of the project.
pub(crate) fn project_file(project: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .filter(|part| !part.is_empty())
        .fold(project.to_path_buf(), |folder, part| folder.join(part))
}

/// The selected entity: its scene, and its id.
pub(crate) fn selected_entity(gui_state: &GuiState) -> Option<(Uuid, Uuid)> {
    match gui_state.selected_item {
        SelectedItem::Entity(scene, entity) => Some((scene, entity)),
        _ => None,
    }
}

/// The paths of an entity's children, and theirs, by name: what tracks can
/// target.
fn child_paths(scene: &Scene, entity: Uuid) -> Vec<String> {
    let mut paths = Vec::new();
    let mut stack: Vec<(Uuid, String)> = vec![(entity, String::new())];
    while let Some((parent, prefix)) = stack.pop() {
        for child in scene.children(parent).collect::<Vec<_>>() {
            let Ok(child_entity) = scene.get_entity(child) else {
                continue;
            };
            let path = if prefix.is_empty() {
                child_entity.name.clone()
            } else {
                format!("{}/{}", prefix, child_entity.name)
            };
            paths.push(path.clone());
            if paths.len() < 200 {
                stack.push((child, path));
            }
        }
    }
    paths.sort();
    paths
}

/// The entity a track's target names, down from `entity`.
fn target_entity(scene: &Scene, entity: Uuid, path: &str) -> Option<Uuid> {
    let mut current = entity;
    for name in path.split('/').filter(|name| !name.is_empty()) {
        current = scene
            .children(current)
            .find(|child| scene.get_entity(*child).is_ok_and(|e| e.name == name))?;
    }
    Some(current)
}

fn value_text(value: &KeyValue) -> String {
    match value {
        KeyValue::Number(n) => format!("{}", n),
        KeyValue::Vector([x, y]) => format!("({}, {})", x, y),
        KeyValue::Boolean(b) => b.to_string(),
        KeyValue::Text(text) => format!("{:?}", text),
    }
}

impl Timeline {
    /// What the viewport shows the selected entity as: the clip at the
    /// playhead, while the window is open on it.
    pub fn preview(&self, gui_state: &GuiState) -> Option<(Uuid, &AnimationClip, f32)> {
        if !gui_state.show_timeline || self.file.is_none() {
            return None;
        }
        let (_, entity) = selected_entity(gui_state)?;
        Some((entity, &self.clip, self.time))
    }

    /// Save the clip to its file.
    fn save(&mut self) {
        let Some((file, _)) = &self.file else {
            return;
        };
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        self.problem = self
            .clip
            .save(file)
            .err()
            .map(|error| format!("Couldn't save {}: {}", file.display(), error));
        if let Some(problem) = &self.problem {
            LOGGER.error(problem.clone());
        }
    }

    /// Show the clip `relative` (a path of the project) names, read from
    /// its file unless it's the one shown.
    fn open(&mut self, project: &Path, relative: &str) {
        if self
            .file
            .as_ref()
            .is_some_and(|(_, shown)| shown == relative)
        {
            return;
        }
        let file = project_file(project, relative);
        let (clip, problem) = match AnimationClip::load(&file) {
            Ok(clip) => (clip, None),
            Err(error) => (
                AnimationClip::new(1.0),
                Some(format!(
                    "{}: {} (editing saves a new clip there)",
                    relative, error
                )),
            ),
        };
        *self = Self {
            file: Some((file, relative.to_string())),
            clip,
            problem,
            ..Self::default()
        };
    }

    /// Make a clip file for an entity named `name` and give it to it.
    fn new_clip(&mut self, gui_state: &mut GuiState, scene_id: Uuid, entity_id: Uuid, name: &str) {
        let stem: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let stem = if stem.is_empty() {
            "clip".to_string()
        } else {
            stem
        };
        let project = gui_state.project_path.clone();
        let relative = (1..)
            .map(|n| match n {
                1 => format!("{}/{}.anim", CLIPS_FOLDER, stem),
                n => format!("{}/{}_{}.anim", CLIPS_FOLDER, stem, n),
            })
            .find(|relative| !project_file(&project, relative).exists())
            .unwrap_or_default();
        let mut clip = AnimationClip::new(1.0);
        clip.looping = true;
        *self = Self {
            file: Some((project_file(&project, &relative), relative.clone())),
            clip,
            ..Self::default()
        };
        self.save();
        if self.problem.is_some() {
            return;
        }
        let entity = gui_state
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(scene_id))
            .and_then(|scene| scene.get_entity_mut(entity_id).ok());
        if let Some(entity) = entity {
            let _ = entity
                .set_or_create_attribute(CLIP_ATTRIBUTE, AttributeValue::String(relative.clone()));
            gui_state.commit_change();
            LOGGER.info(format!("New clip {} for '{}'", relative, name));
        }
    }

    /// Key the current value of a track's attribute at the playhead.
    fn key(&mut self, scene: &Scene, entity: Uuid, track: usize) {
        let Some(track_ref) = self.clip.tracks.get(track) else {
            return;
        };
        let Some(value) = target_entity(scene, entity, &track_ref.target)
            .and_then(|target| scene.get_entity(target).ok())
            .and_then(|target| target.attribute(&track_ref.attribute))
            .map(|attribute| key_value(&attribute.value))
        else {
            self.problem = Some(format!(
                "{} has no {} to key",
                if track_ref.target.is_empty() {
                    "The entity"
                } else {
                    &track_ref.target
                },
                track_ref.attribute
            ));
            return;
        };
        let time = self.time;
        let keys = &mut self.clip.tracks[track].keys;
        let index = match keys
            .iter()
            .position(|key| (key.time - time).abs() < SNAP / 2.0)
        {
            Some(index) => {
                keys[index].value = value;
                index
            }
            None => {
                let index = keys.partition_point(|key| key.time < time);
                keys.insert(
                    index,
                    Keyframe {
                        time,
                        value,
                        ease: None,
                    },
                );
                index
            }
        };
        self.selected = Some(Selection::Key(track, index));
        self.problem = None;
        self.save();
    }

    /// Show the window, when it's open.
    pub fn show(&mut self, ctx: &egui::Context, gui_state: &mut GuiState) {
        if !gui_state.show_timeline {
            return;
        }
        let mut open = true;
        egui::Window::new("Animation")
            .open(&mut open)
            .default_size([640.0, 260.0])
            .resizable(true)
            .show(ctx, |ui| self.contents(ui, gui_state));
        if !open {
            gui_state.show_timeline = false;
            self.playing = false;
        }
        if self.playing {
            let dt = ctx.input(|i| i.stable_dt).min(0.1);
            self.time += dt;
            if self.time > self.clip.length {
                if self.clip.looping && self.clip.length > 0.0 {
                    self.time %= self.clip.length;
                } else {
                    self.time = self.clip.length;
                    self.playing = false;
                }
            }
            ctx.request_repaint();
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui, gui_state: &mut GuiState) {
        let Some((scene_id, entity_id)) = selected_entity(gui_state) else {
            ui.label("Select an entity to animate it.");
            return;
        };
        let Some((name, clip_path)) = gui_state
            .scene_manager
            .as_ref()
            .and_then(|manager| manager.get_scene(scene_id))
            .and_then(|scene| scene.get_entity(entity_id).ok())
            .map(|entity| {
                let clip = entity
                    .get_string(CLIP_ATTRIBUTE)
                    .map(str::trim)
                    .filter(|clip| !clip.is_empty())
                    .map(str::to_string);
                (entity.name.clone(), clip)
            })
        else {
            ui.label("Select an entity to animate it.");
            return;
        };
        let Some(clip_path) = clip_path else {
            self.file = None;
            ui.label(format!("'{}' plays no clip.", name));
            if ui
                .button("New Clip")
                .on_hover_text(format!(
                    "Make a clip file in {} and set the entity's clip attribute to it",
                    CLIPS_FOLDER
                ))
                .clicked()
            {
                self.new_clip(gui_state, scene_id, entity_id, &name);
            }
            return;
        };
        let project = gui_state.project_path.clone();
        self.open(&project, &clip_path);

        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&clip_path).strong());
            let play = if self.playing { "⏸" } else { "▶" };
            if ui
                .button(play)
                .on_hover_text("Preview it playing")
                .clicked()
            {
                self.playing = !self.playing;
            }
            if ui.button("⏮").on_hover_text("Back to the start").clicked() {
                self.time = 0.0;
            }
            ui.label("Time");
            ui.add(
                egui::DragValue::new(&mut self.time)
                    .range(0.0..=self.clip.length)
                    .speed(0.01)
                    .suffix(" s"),
            );
            ui.label("Length");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut self.clip.length)
                        .range(0.01..=3600.0)
                        .speed(0.05)
                        .suffix(" s"),
                )
                .changed();
            changed |= ui.checkbox(&mut self.clip.looping, "Loop").changed();
        });
        if let Some(problem) = &self.problem {
            ui.colored_label(ui.visuals().warn_fg_color, problem);
        }
        ui.separator();

        let scene = gui_state
            .scene_manager
            .as_ref()
            .and_then(|manager| manager.get_scene(scene_id))
            .cloned();
        let Some(scene) = scene else {
            return;
        };
        changed |= self.timeline(ui, &scene, entity_id);
        ui.separator();
        changed |= self.selection_editor(ui);
        ui.separator();
        changed |= self.adders(ui, &scene, entity_id);
        if changed {
            // Keys may have been moved past others, or past the end
            self.clip.length = self.clip.length.max(0.01);
            let length = self.clip.length;
            for track in &mut self.clip.tracks {
                for key in &mut track.keys {
                    key.time = key.time.clamp(0.0, length);
                }
            }
            for event in &mut self.clip.events {
                event.time = event.time.clamp(0.0, length);
            }
            let _ = self.clip.check();
            self.time = self.time.min(length);
            self.save();
        }
    }

    /// The tracks, events and playhead; whether the clip changed.
    fn timeline(&mut self, ui: &mut egui::Ui, scene: &Scene, entity: Uuid) -> bool {
        let mut changed = false;
        let label_width = 160.0;
        let rows = self.clip.tracks.len() + 2;
        let width = ui.available_width().max(label_width + 100.0);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(width, ROW * rows as f32), egui::Sense::hover());
        let lane =
            egui::Rect::from_min_max(egui::pos2(rect.left() + label_width, rect.top()), rect.max);
        let length = self.clip.length.max(0.01);
        let x_of = |time: f32| lane.left() + 6.0 + (lane.width() - 12.0) * time / length;
        let time_at = |x: f32| {
            (((x - lane.left() - 6.0) / (lane.width() - 12.0)) * length).clamp(0.0, length)
        };
        let snap = |time: f32| (time / SNAP).round() * SNAP;
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals().clone();
        let row_rect = |row: usize| {
            egui::Rect::from_min_size(
                egui::pos2(rect.left(), rect.top() + row as f32 * ROW),
                egui::vec2(rect.width(), ROW),
            )
        };

        // The ruler: click or drag to move the playhead
        let ruler = row_rect(0);
        let ruler_lane = ruler.intersect(lane);
        let response = ui.interact(
            ruler_lane,
            ui.make_persistent_id("ruler"),
            egui::Sense::click_and_drag(),
        );
        if let Some(pointer) = response.interact_pointer_pos()
            && (response.clicked() || response.dragged())
        {
            self.time = snap(time_at(pointer.x));
            self.playing = false;
        }
        painter.rect_filled(ruler_lane, 2.0, visuals.faint_bg_color);
        let step: f32 = if length > 10.0 { 1.0 } else { 0.1 };
        // Counted, not added up: sums of 0.1 miss the whole seconds
        let ticks = (length / step + 1e-3).floor() as u32;
        for count in 0..=ticks {
            let tick = count as f32 * step;
            let whole = count % 10 == 0 || step >= 1.0;
            let x = x_of(tick);
            let top = if whole {
                ruler.top() + 4.0
            } else {
                ruler.bottom() - 6.0
            };
            painter.line_segment(
                [egui::pos2(x, top), egui::pos2(x, ruler.bottom())],
                egui::Stroke::new(1.0, visuals.weak_text_color()),
            );
            if whole {
                // Right of its tick, but left of it at the lane's end
                let (x, align) = if x + 24.0 > lane.right() {
                    (x - 2.0, egui::Align2::RIGHT_TOP)
                } else {
                    (x + 2.0, egui::Align2::LEFT_TOP)
                };
                painter.text(
                    egui::pos2(x, ruler.top() + 2.0),
                    align,
                    format!("{:.1}", tick),
                    egui::FontId::proportional(10.0),
                    visuals.text_color(),
                );
            }
        }
        painter.text(
            egui::pos2(rect.left() + 4.0, ruler.center().y),
            egui::Align2::LEFT_CENTER,
            "Tracks",
            egui::FontId::proportional(12.0),
            visuals.strong_text_color(),
        );

        // Each track: its name, a key button, a remove button, its keys
        let mut removed = None;
        let mut keyed = None;
        for (index, track) in self.clip.tracks.iter_mut().enumerate() {
            let row = row_rect(index + 1);
            let name = if track.target.is_empty() {
                track.attribute.clone()
            } else {
                format!("{}.{}", track.target, track.attribute)
            };
            let label = egui::Rect::from_min_size(row.min, egui::vec2(label_width - 68.0, ROW));
            ui.put(label, egui::Label::new(name).truncate());
            let key_button = egui::Rect::from_min_size(
                egui::pos2(rect.left() + label_width - 66.0, row.top() + 1.0),
                egui::vec2(36.0, ROW - 2.0),
            );
            if ui
                .put(key_button, egui::Button::new("Key"))
                .on_hover_text("Key its value now at the playhead")
                .clicked()
            {
                keyed = Some(index);
            }
            let remove = egui::Rect::from_min_size(
                egui::pos2(key_button.right() + 2.0, key_button.top()),
                egui::vec2(24.0, ROW - 2.0),
            );
            if ui
                .put(remove, egui::Button::new("✖"))
                .on_hover_text("Remove the track")
                .clicked()
            {
                removed = Some(index);
            }
            let row_lane = row.intersect(lane);
            painter.rect_filled(
                row_lane.shrink2(egui::vec2(0.0, 2.0)),
                2.0,
                visuals.extreme_bg_color,
            );
            for (key_index, key) in track.keys.iter_mut().enumerate() {
                let center = egui::pos2(x_of(key.time), row.center().y);
                let hit = egui::Rect::from_center_size(center, egui::vec2(12.0, ROW));
                let id = ui.make_persistent_id(("key", index, key_index));
                let response = ui.interact(hit, id, egui::Sense::click_and_drag());
                if response.clicked() || response.drag_started() {
                    self.selected = Some(Selection::Key(index, key_index));
                    self.time = key.time;
                    self.playing = false;
                }
                if response.dragged()
                    && let Some(pointer) = response.interact_pointer_pos()
                {
                    key.time = snap(time_at(pointer.x));
                    self.time = key.time;
                }
                if response.drag_stopped() {
                    changed = true;
                }
                let selected = self.selected == Some(Selection::Key(index, key_index));
                let color = if selected {
                    visuals.selection.bg_fill
                } else {
                    visuals.text_color()
                };
                let r = 5.0;
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        center + egui::vec2(0.0, -r),
                        center + egui::vec2(r, 0.0),
                        center + egui::vec2(0.0, r),
                        center + egui::vec2(-r, 0.0),
                    ],
                    color,
                    egui::Stroke::NONE,
                ));
            }
        }
        // A key button pressed: key it (the tracks aren't borrowed now)
        if let Some(track) = keyed {
            self.key(scene, entity, track);
        }
        if let Some(index) = removed {
            self.clip.tracks.remove(index);
            self.selected = None;
            changed = true;
        }

        // Events
        let row = row_rect(self.clip.tracks.len() + 1);
        painter.text(
            egui::pos2(rect.left() + 4.0, row.center().y),
            egui::Align2::LEFT_CENTER,
            "Events",
            egui::FontId::proportional(12.0),
            visuals.strong_text_color(),
        );
        for (index, event) in self.clip.events.iter_mut().enumerate() {
            let x = x_of(event.time);
            let marker = egui::Rect::from_min_size(
                egui::pos2(x - 3.0, row.top() + 3.0),
                egui::vec2(6.0, ROW - 6.0),
            );
            let response = ui.interact(
                marker.expand(3.0),
                ui.make_persistent_id(("event", index)),
                egui::Sense::click_and_drag(),
            );
            if response.clicked() || response.drag_started() {
                self.selected = Some(Selection::Event(index));
                self.time = event.time;
            }
            if response.dragged()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                event.time = snap(time_at(pointer.x));
                self.time = event.time;
            }
            if response.drag_stopped() {
                changed = true;
            }
            let selected = self.selected == Some(Selection::Event(index));
            let color = if selected {
                visuals.selection.bg_fill
            } else {
                visuals.warn_fg_color
            };
            painter.rect_filled(marker, 1.0, color);
            painter.text(
                egui::pos2(x + 5.0, row.center().y),
                egui::Align2::LEFT_CENTER,
                &event.name,
                egui::FontId::proportional(10.0),
                visuals.text_color(),
            );
        }

        // The playhead
        let x = x_of(self.time.min(length));
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(2.0, egui::Color32::from_rgb(230, 70, 70)),
        );
        // What comes next goes under the timeline: the widgets put on its
        // rows moved the layout's cursor back up to them
        ui.advance_cursor_after_rect(rect);
        changed
    }

    /// The selected key's or event's settings; whether the clip changed.
    fn selection_editor(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let mut delete = false;
        match self.selected {
            Some(Selection::Key(track, index)) => {
                let Some(track_ref) = self.clip.tracks.get_mut(track) else {
                    return false;
                };
                let attribute = track_ref.attribute.clone();
                let Some(key) = track_ref.keys.get_mut(index) else {
                    return false;
                };
                ui.horizontal(|ui| {
                    ui.label(format!("{} key", attribute));
                    ui.label("at");
                    changed |= ui
                        .add(egui::DragValue::new(&mut key.time).speed(0.01).suffix(" s"))
                        .changed();
                    ui.label(format!("= {}", value_text(&key.value)));
                    let ease = key.ease.clone().unwrap_or_else(|| "linear".to_string());
                    egui::ComboBox::from_id_salt("key ease")
                        .selected_text(&ease)
                        .show_ui(ui, |ui| {
                            for name in
                                std::iter::once(STEP).chain(EASES.iter().map(|(_, name)| *name))
                            {
                                if ui.selectable_label(ease == name, name).clicked() {
                                    key.ease = (name != "linear").then(|| name.to_string());
                                    changed = true;
                                }
                            }
                        })
                        .response
                        .on_hover_text("How the value goes from this key to the next");
                    delete = ui.button("Delete Key").clicked();
                });
                if delete {
                    self.clip.tracks[track].keys.remove(index);
                }
            }
            Some(Selection::Event(index)) => {
                let Some(event) = self.clip.events.get_mut(index) else {
                    return false;
                };
                ui.horizontal(|ui| {
                    ui.label("Event");
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut event.name).desired_width(120.0))
                        .lost_focus();
                    ui.label("at");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut event.time)
                                .speed(0.01)
                                .suffix(" s"),
                        )
                        .changed();
                    delete = ui.button("Delete Event").clicked();
                });
                if delete {
                    self.clip.events.remove(index);
                }
            }
            None => {
                ui.label(
                    "Click a key or an event to change it; Key keys a track's value at the playhead.",
                );
            }
        }
        if delete {
            self.selected = None;
        }
        changed || delete
    }

    /// Adding tracks and events; whether the clip changed.
    fn adders(&mut self, ui: &mut egui::Ui, scene: &Scene, entity: Uuid) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            let targets = child_paths(scene, entity);
            let shown = if self.new_target.is_empty() {
                "(the entity)".to_string()
            } else {
                self.new_target.clone()
            };
            egui::ComboBox::from_id_salt("track target")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.new_target, String::new(), "(the entity)");
                    for path in targets {
                        ui.selectable_value(&mut self.new_target, path.clone(), path);
                    }
                })
                .response
                .on_hover_text("Whose attribute: the entity's, or a child's");
            let attributes: Vec<String> = target_entity(scene, entity, &self.new_target)
                .and_then(|target| scene.get_entity(target).ok())
                .map(|target| {
                    let mut names: Vec<String> = target
                        .attributes
                        .values()
                        .filter(|attribute| attribute.name != CLIP_ATTRIBUTE)
                        .map(|attribute| attribute.name.clone())
                        .collect();
                    names.sort();
                    names
                })
                .unwrap_or_default();
            if !attributes.contains(&self.new_attribute) {
                self.new_attribute = attributes.first().cloned().unwrap_or_default();
            }
            egui::ComboBox::from_id_salt("track attribute")
                .selected_text(self.new_attribute.clone())
                .show_ui(ui, |ui| {
                    for name in &attributes {
                        ui.selectable_value(&mut self.new_attribute, name.clone(), name);
                    }
                });
            let exists = self.clip.tracks.iter().any(|track| {
                track.target == self.new_target && track.attribute == self.new_attribute
            });
            if ui
                .add_enabled(
                    !self.new_attribute.is_empty() && !exists,
                    egui::Button::new("Add Track"),
                )
                .on_hover_text(
                    "Animate this attribute: a first key of its value now, at the playhead",
                )
                .clicked()
            {
                self.clip.tracks.push(Track {
                    target: self.new_target.clone(),
                    attribute: self.new_attribute.clone(),
                    keys: Vec::new(),
                });
                let track = self.clip.tracks.len() - 1;
                self.key(scene, entity, track);
                changed = true;
            }
            ui.separator();
            ui.add(egui::TextEdit::singleline(&mut self.new_event).desired_width(90.0));
            if ui
                .add_enabled(
                    !self.new_event.trim().is_empty(),
                    egui::Button::new("Add Event"),
                )
                .on_hover_text("At the playhead: the entity's scripts get on_animation_event")
                .clicked()
            {
                self.clip.events.push(ClipEvent {
                    time: self.time,
                    name: self.new_event.trim().to_string(),
                });
                changed = true;
            }
        });
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_child_paths_go_down_by_name() {
        let mut scene = Scene::new("paths").unwrap();
        let body = scene.create_entity("body").unwrap();
        let arm = scene.create_entity("arm").unwrap();
        let hand = scene.create_entity("hand").unwrap();
        scene.get_entity_mut(arm).unwrap().parent = Some(body);
        scene.get_entity_mut(hand).unwrap().parent = Some(arm);
        assert_eq!(child_paths(&scene, body), ["arm", "arm/hand"]);
        assert_eq!(target_entity(&scene, body, "arm/hand"), Some(hand));
        assert_eq!(target_entity(&scene, body, ""), Some(body));
        assert_eq!(target_entity(&scene, body, "leg"), None);
    }
}

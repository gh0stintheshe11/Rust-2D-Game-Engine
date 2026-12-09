//! The Animator window: the selected entity's state machine (its `animator`
//! attribute's file, see `rust_2d_game_engine::animation::Animator`) as a
//! graph: states are boxes, dragged to place them, and transitions arrows
//! between them. A click on a state or an arrow shows it below, to change
//! it. Every change is saved to the file at once, once the animator checks
//! out. While the game plays, the state the entity is in is lit.

use std::path::{Path, PathBuf};

use eframe::egui;
use rust_2d_game_engine::animation::{
    ANIMATOR_ATTRIBUTE, ANIMATOR_STATE, ANY_STATE, Animator, AnimatorState, CLIP_ATTRIBUTE,
    CLIP_EXTENSION, Condition, Transition,
};
use rust_2d_game_engine::logger::LOGGER;
use rust_2d_game_engine::runtime::{GameRuntime, RuntimeState};
use rust_2d_game_engine::scene::AttributeValue;
use uuid::Uuid;

use crate::panels::timeline::{CLIPS_FOLDER, project_file, selected_entity};
use crate::state::GuiState;

/// A state's box on the graph.
const BOX: egui::Vec2 = egui::vec2(120.0, 34.0);
/// The graph's height.
const GRAPH_HEIGHT: f32 = 230.0;
/// Where the box of transitions from any state is.
const ANY_BOX: egui::Pos2 = egui::pos2(12.0, 12.0);
/// How near an arrow a click selects it.
const ARROW_REACH: f32 = 6.0;

/// What's selected on the graph.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Selection {
    State(usize),
    Transition(usize),
}

/// The Animator window's state.
#[derive(Default)]
pub struct AnimatorWindow {
    /// The animator's file, and its path as the entity names it
    file: Option<(PathBuf, String)>,
    animator: Option<Animator>,
    selected: Option<Selection>,
    /// The selected transition's conditions as typed, one a line
    conditions: String,
    /// Where the graph's origin is, as it's dragged around
    offset: egui::Vec2,
    /// Why the animator can't be shown or saved
    problem: Option<String>,
}

/// Where a state's box goes on the graph (its top-left corner), before
/// it's dragged: around an ellipse, the first at the top, so arrows go
/// between boxes rather than through them.
fn place(index: usize, count: usize, state: &AnimatorState) -> egui::Pos2 {
    if let Some([x, y]) = state.position {
        return egui::pos2(x, y);
    }
    let angle =
        index as f32 / count.max(1) as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
    egui::pos2(330.0, 105.0) + egui::vec2(angle.cos() * 190.0, angle.sin() * 70.0) - BOX / 2.0
}

/// The points along an arrow's curve from `start` to `end` bending
/// through `control`, for clicks to find it.
fn curve_points(start: egui::Pos2, control: egui::Pos2, end: egui::Pos2) -> Vec<egui::Pos2> {
    (0..=16)
        .map(|step| {
            let t = step as f32 / 16.0;
            let u = 1.0 - t;
            (start.to_vec2() * (u * u)
                + control.to_vec2() * (2.0 * u * t)
                + end.to_vec2() * (t * t))
                .to_pos2()
        })
        .collect()
}

/// Where a line from `from` toward `to` leaves a box of `BOX`'s size
/// around `from`.
fn box_edge(from: egui::Pos2, to: egui::Pos2) -> egui::Pos2 {
    let direction = to - from;
    if direction.length() < 1e-3 {
        return from;
    }
    let half = BOX / 2.0;
    let scale = (half.x / direction.x.abs().max(1e-6)).min(half.y / direction.y.abs().max(1e-6));
    from + direction * scale.min(1.0)
}

/// How far `point` is from the segment `a`-`b`.
fn distance_to_segment(point: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 {
        ((point - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + ab * t).distance(point)
}

/// The clip files of a project, under its `assets` folder, as the project
/// names them.
fn project_clips(project: &Path) -> Vec<String> {
    let mut clips = Vec::new();
    let mut folders = vec![(project.join("assets"), 0)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && depth < 6 {
                folders.push((path, depth + 1));
            } else if path.extension().is_some_and(|ext| ext == CLIP_EXTENSION)
                && let Some(relative) = crate::project::relative(&path, project)
            {
                clips.push(relative);
            }
        }
    }
    clips.sort();
    clips
}

impl AnimatorWindow {
    /// Show the window, when it's open. `runtime` is the editor's game, to
    /// light the state the entity is in while it plays.
    pub fn show(&mut self, ctx: &egui::Context, gui_state: &mut GuiState, runtime: &GameRuntime) {
        if !gui_state.show_animator {
            return;
        }
        let mut open = true;
        egui::Window::new("Animator")
            .open(&mut open)
            .default_size([680.0, 420.0])
            .resizable(true)
            .show(ctx, |ui| self.contents(ui, gui_state, runtime));
        if !open {
            gui_state.show_animator = false;
        }
        if runtime.get_state() == RuntimeState::Playing {
            ctx.request_repaint();
        }
    }

    /// Show the animator `relative` (a path of the project) names, read
    /// from its file unless it's the one shown.
    fn open(&mut self, project: &Path, relative: &str) {
        if self
            .file
            .as_ref()
            .is_some_and(|(_, shown)| shown == relative)
        {
            return;
        }
        let file = project_file(project, relative);
        let (animator, problem) = match Animator::load(&file) {
            Ok(animator) => (Some(animator), None),
            Err(error) => (None, Some(format!("{}: {}", relative, error))),
        };
        *self = Self {
            file: Some((file, relative.to_string())),
            animator,
            problem,
            ..Self::default()
        };
    }

    /// Save the animator to its file, if it checks out.
    fn save(&mut self) {
        let (Some((file, _)), Some(animator)) = (&self.file, &self.animator) else {
            return;
        };
        self.problem = match animator.check() {
            Err(problem) => Some(format!("Not saved: {}", problem)),
            Ok(()) => {
                if let Some(folder) = file.parent() {
                    let _ = std::fs::create_dir_all(folder);
                }
                animator.save(file).err().map(|error| {
                    let problem = format!("Couldn't save {}: {}", file.display(), error);
                    LOGGER.error(problem.clone());
                    problem
                })
            }
        };
    }

    /// Make an animator file for an entity named `name`, with one state
    /// playing the clip it plays (`clip`), and give it to it.
    fn new_animator(
        &mut self,
        gui_state: &mut GuiState,
        (scene_id, entity_id): (Uuid, Uuid),
        name: &str,
        clip: &str,
    ) {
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
            "animator".to_string()
        } else {
            stem
        };
        let project = gui_state.project_path.clone();
        let relative = (1..)
            .map(|n| match n {
                1 => format!("{}/{}.animator", CLIPS_FOLDER, stem),
                n => format!("{}/{}_{}.animator", CLIPS_FOLDER, stem, n),
            })
            .find(|relative| !project_file(&project, relative).exists())
            .unwrap_or_default();
        *self = Self {
            file: Some((project_file(&project, &relative), relative.clone())),
            animator: Some(Animator::new("idle", clip)),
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
            let _ = entity.set_or_create_attribute(
                ANIMATOR_ATTRIBUTE,
                AttributeValue::String(relative.clone()),
            );
            gui_state.commit_change();
            LOGGER.info(format!("New animator {} for '{}'", relative, name));
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui, gui_state: &mut GuiState, runtime: &GameRuntime) {
        let Some((scene_id, entity_id)) = selected_entity(gui_state) else {
            ui.label("Select an entity to give it a state machine.");
            return;
        };
        let Some((name, animator_path, clip)) = gui_state
            .scene_manager
            .as_ref()
            .and_then(|manager| manager.get_scene(scene_id))
            .and_then(|scene| scene.get_entity(entity_id).ok())
            .map(|entity| {
                let animator = entity
                    .get_string(ANIMATOR_ATTRIBUTE)
                    .map(str::trim)
                    .filter(|animator| !animator.is_empty())
                    .map(str::to_string);
                let clip = entity
                    .get_string(CLIP_ATTRIBUTE)
                    .unwrap_or_default()
                    .to_string();
                (entity.name.clone(), animator, clip)
            })
        else {
            ui.label("Select an entity to give it a state machine.");
            return;
        };
        let Some(animator_path) = animator_path else {
            self.file = None;
            ui.label(format!("'{}' has no animator.", name));
            if ui
                .button("New Animator")
                .on_hover_text(format!(
                    "Make a state machine file in {} (a state playing the entity's clip) and set the entity's animator attribute to it",
                    CLIPS_FOLDER
                ))
                .clicked()
            {
                self.new_animator(gui_state, (scene_id, entity_id), &name, &clip);
            }
            return;
        };
        let project = gui_state.project_path.clone();
        self.open(&project, &animator_path);
        // The state the entity is in, while the game plays
        let live = (runtime.get_state() != RuntimeState::Stopped)
            .then(|| {
                let manager = runtime.get_scene_manager();
                manager
                    .get_active_scene()
                    .and_then(|scene| scene.get_entity(entity_id).ok())
                    .and_then(|entity| entity.get_string(ANIMATOR_STATE))
                    .map(str::to_string)
            })
            .flatten();

        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&animator_path).strong());
            if self.animator.is_some() {
                if ui
                    .button("Add State")
                    .on_hover_text("A new state, playing no clip yet")
                    .clicked()
                {
                    changed |= self.add_state();
                }
                if ui
                    .button("Add Transition")
                    .on_hover_text("From the selected state (or the first) to another")
                    .clicked()
                {
                    changed |= self.add_transition();
                }
            }
            if let Some(state) = &live {
                ui.label(format!("Playing: {}", state));
            }
        });
        if let Some(problem) = &self.problem {
            ui.colored_label(ui.visuals().warn_fg_color, problem);
        }
        if self.animator.is_none() {
            return;
        }
        ui.separator();
        changed |= self.graph(ui, live.as_deref());
        ui.separator();
        changed |= self.selection_editor(ui, gui_state, (scene_id, entity_id), &project);
        if changed {
            self.save();
        }
    }

    /// A new state, named `state`, `state_2`, ...; selected.
    fn add_state(&mut self) -> bool {
        let Some(animator) = &mut self.animator else {
            return false;
        };
        let name = (1..)
            .map(|n| match n {
                1 => "state".to_string(),
                n => format!("state_{}", n),
            })
            .find(|name| animator.state(name).is_none())
            .unwrap_or_default();
        animator.states.push(AnimatorState {
            name,
            clip: String::new(),
            speed: 1.0,
            looping: None,
            position: None,
        });
        self.selected = Some(Selection::State(animator.states.len() - 1));
        true
    }

    /// A transition from the selected state (or the first) to the next
    /// one; selected.
    fn add_transition(&mut self) -> bool {
        let Some(animator) = &mut self.animator else {
            return false;
        };
        let from = match self.selected {
            Some(Selection::State(index)) => index,
            _ => 0,
        };
        let count = animator.states.len();
        let (Some(from_state), Some(to_state)) = (
            animator.states.get(from),
            animator.states.get((from + 1) % count.max(1)),
        ) else {
            return false;
        };
        animator.transitions.push(Transition {
            from: from_state.name.clone(),
            to: to_state.name.clone(),
            when: Vec::new(),
            at_end: false,
            blend: 0.1,
            consume: false,
        });
        let index = animator.transitions.len() - 1;
        self.select(Some(Selection::Transition(index)));
        true
    }

    fn select(&mut self, selection: Option<Selection>) {
        self.selected = selection;
        if let (Some(Selection::Transition(index)), Some(animator)) = (selection, &self.animator)
            && let Some(transition) = animator.transitions.get(index)
        {
            self.conditions = transition.when.join("\n");
        }
    }

    /// The graph: states' boxes, which drag, and the transitions' arrows;
    /// a click selects one. Whether the animator changed (a box moved).
    fn graph(&mut self, ui: &mut egui::Ui, live: Option<&str>) -> bool {
        let Some(animator) = &self.animator else {
            return false;
        };
        let width = ui.available_width().max(300.0);
        let (rect, background) = ui.allocate_exact_size(
            egui::vec2(width, GRAPH_HEIGHT),
            egui::Sense::click_and_drag(),
        );
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals().clone();
        painter.rect_filled(rect, 4.0, visuals.extreme_bg_color);
        let origin = rect.min + self.offset;
        let count = animator.states.len();
        let boxes: Vec<egui::Rect> = animator
            .states
            .iter()
            .enumerate()
            .map(|(index, state)| {
                egui::Rect::from_min_size(origin + place(index, count, state).to_vec2(), BOX)
            })
            .collect();
        let any_box = egui::Rect::from_min_size(origin + ANY_BOX.to_vec2(), BOX);
        let box_of = |name: &str| -> Option<egui::Rect> {
            if name == ANY_STATE {
                return Some(any_box);
            }
            let index = animator
                .states
                .iter()
                .position(|state| state.name == name)?;
            boxes.get(index).copied()
        };

        // The arrows, under the boxes, each bending to its left (so two
        // ways between the same states go apart); the points along each
        // are what a click finds
        let mut arrows: Vec<(usize, Vec<egui::Pos2>)> = Vec::new();
        for (index, transition) in animator.transitions.iter().enumerate() {
            let (Some(from), Some(to)) = (box_of(&transition.from), box_of(&transition.to)) else {
                continue;
            };
            let selected = self.selected == Some(Selection::Transition(index));
            let color = if selected {
                visuals.selection.stroke.color
            } else {
                visuals.text_color()
            };
            let stroke = egui::Stroke::new(if selected { 2.5 } else { 1.5 }, color);
            if transition.from == transition.to {
                // To itself: a loop over the box
                let center = egui::pos2(from.center().x, from.top() - 8.0);
                painter.circle_stroke(center, 8.0, stroke);
                let ring = (0..=16)
                    .map(|step| {
                        let angle = step as f32 / 16.0 * std::f32::consts::TAU;
                        center + egui::vec2(angle.cos(), angle.sin()) * 8.0
                    })
                    .collect();
                arrows.push((index, ring));
                continue;
            }
            let chord = to.center() - from.center();
            let length = chord.length().max(1.0);
            let left = egui::vec2(chord.y, -chord.x) / length;
            let control = from.center() + chord / 2.0 + left * (length * 0.2).clamp(14.0, 60.0);
            let start = box_edge(from.center(), control);
            let end = box_edge(to.center(), control);
            painter.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
                [start, control, end],
                false,
                egui::Color32::TRANSPARENT,
                stroke,
            ));
            let direction = (end - control).normalized();
            let normal = egui::vec2(-direction.y, direction.x);
            let head = [
                end,
                end - direction * 9.0 + normal * 4.5,
                end - direction * 9.0 - normal * 4.5,
            ];
            painter.add(egui::Shape::convex_polygon(
                head.to_vec(),
                color,
                egui::Stroke::NONE,
            ));
            arrows.push((index, curve_points(start, control, end)));
        }

        // The box of transitions from any state, when it has some
        let any_used = animator
            .transitions
            .iter()
            .any(|transition| transition.from == ANY_STATE);
        if any_used {
            painter.rect_stroke(
                any_box,
                6.0,
                egui::Stroke::new(1.0, visuals.weak_text_color()),
                egui::StrokeKind::Inside,
            );
            painter.text(
                any_box.center(),
                egui::Align2::CENTER_CENTER,
                "Any State",
                egui::FontId::proportional(13.0),
                visuals.weak_text_color(),
            );
        }

        // The states' boxes: the start's outlined in green, the selected
        // one's in the selection's color, the one playing lit
        let mut clicked_state = None;
        let mut dragged = None;
        let mut dropped = false;
        for (index, (state, area)) in animator.states.iter().zip(&boxes).enumerate() {
            let response = ui.interact(
                *area,
                ui.make_persistent_id(("animator state", index)),
                egui::Sense::click_and_drag(),
            );
            if response.clicked() || response.drag_started() {
                clicked_state = Some(index);
            }
            if response.dragged() {
                dragged = Some((index, response.drag_delta()));
            }
            dropped |= response.drag_stopped();
            let playing = live == Some(state.name.as_str());
            let fill = if playing {
                visuals.selection.bg_fill
            } else {
                visuals.widgets.inactive.bg_fill
            };
            painter.rect_filled(*area, 6.0, fill);
            let outline = if self.selected == Some(Selection::State(index)) {
                egui::Stroke::new(2.5, visuals.selection.stroke.color)
            } else if state.name == animator.start {
                egui::Stroke::new(2.0, egui::Color32::from_rgb(90, 190, 110))
            } else {
                egui::Stroke::new(1.0, visuals.widgets.inactive.bg_stroke.color)
            };
            painter.rect_stroke(*area, 6.0, outline, egui::StrokeKind::Inside);
            painter.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                &state.name,
                egui::FontId::proportional(14.0),
                visuals.strong_text_color(),
            );
        }

        // The arrow near a point, if any
        let arrow_at = |pointer: egui::Pos2| {
            arrows
                .iter()
                .map(|(index, points)| {
                    let distance = points
                        .windows(2)
                        .map(|pair| distance_to_segment(pointer, pair[0], pair[1]))
                        .fold(f32::MAX, f32::min);
                    (*index, distance)
                })
                .filter(|(_, distance)| *distance <= ARROW_REACH)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(index, _)| index)
        };
        let hovered_arrow = background.hover_pos().and_then(arrow_at);
        let background = match hovered_arrow.and_then(|index| animator.transitions.get(index)) {
            Some(transition) => {
                let from = if transition.from == ANY_STATE {
                    "any state"
                } else {
                    transition.from.as_str()
                };
                let mut text = format!("{} -> {}", from, transition.to);
                if !transition.when.is_empty() {
                    text += &format!(" when {}", transition.when.join(", "));
                }
                if transition.at_end {
                    text += " (at its clip's end)";
                }
                background.on_hover_text_at_pointer(text)
            }
            None => background,
        };
        let mut changed = false;
        if let Some(index) = clicked_state {
            self.select(Some(Selection::State(index)));
        } else if background.clicked()
            && let Some(pointer) = background.interact_pointer_pos()
        {
            // An arrow near the click, or nothing
            self.select(arrow_at(pointer).map(Selection::Transition));
        }
        if let Some((index, delta)) = dragged
            && let Some(animator) = &mut self.animator
            && let Some(state) = animator.states.get_mut(index)
        {
            let at = place(index, count, state) + delta;
            state.position = Some([at.x.round(), at.y.round()]);
        } else if background.dragged() {
            self.offset += background.drag_delta();
        }
        changed |= dropped;
        changed
    }

    /// The selected state's or transition's settings; whether the
    /// animator changed.
    fn selection_editor(
        &mut self,
        ui: &mut egui::Ui,
        gui_state: &mut GuiState,
        entity: (Uuid, Uuid),
        project: &Path,
    ) -> bool {
        match self.selected {
            Some(Selection::State(index)) => {
                self.state_editor(ui, gui_state, entity, project, index)
            }
            Some(Selection::Transition(index)) => self.transition_editor(ui, index),
            None => {
                ui.label(
                    "Click a state or an arrow to change it. Each frame, the first transition from the entity's state whose conditions hold is taken.",
                );
                false
            }
        }
    }

    fn state_editor(
        &mut self,
        ui: &mut egui::Ui,
        gui_state: &mut GuiState,
        (scene_id, entity_id): (Uuid, Uuid),
        project: &Path,
        index: usize,
    ) -> bool {
        let Some(animator) = &mut self.animator else {
            return false;
        };
        let Some(state) = animator.states.get(index).cloned() else {
            return false;
        };
        let mut edited = state.clone();
        let mut changed = false;
        let mut delete = false;
        let mut edit_clip = false;
        let is_start = animator.start == state.name;
        ui.horizontal(|ui| {
            ui.label("State");
            changed |= ui
                .add(egui::TextEdit::singleline(&mut edited.name).desired_width(110.0))
                .lost_focus();
            ui.label("Clip");
            let shown = if edited.clip.is_empty() {
                "(none)".to_string()
            } else {
                edited.clip.clone()
            };
            egui::ComboBox::from_id_salt("state clip")
                .selected_text(shown)
                .width(220.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(edited.clip.is_empty(), "(none)")
                        .clicked()
                    {
                        edited.clip.clear();
                        changed = true;
                    }
                    for clip in project_clips(project) {
                        if ui.selectable_label(edited.clip == clip, &clip).clicked() {
                            edited.clip = clip;
                            changed = true;
                        }
                    }
                });
            edit_clip = ui
                .add_enabled(!edited.clip.is_empty(), egui::Button::new("Edit Clip"))
                .on_hover_text("Show it in the Animation window (the entity plays it there)")
                .clicked();
        });
        ui.horizontal(|ui| {
            ui.label("Speed");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut edited.speed)
                        .range(0.0..=100.0)
                        .speed(0.05),
                )
                .changed();
            ui.label("Loop");
            let shown = match edited.looping {
                None => "as the clip says",
                Some(true) => "yes",
                Some(false) => "no",
            };
            egui::ComboBox::from_id_salt("state loop")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for (value, label) in [
                        (None, "as the clip says"),
                        (Some(true), "yes"),
                        (Some(false), "no"),
                    ] {
                        changed |= ui
                            .selectable_value(&mut edited.looping, value, label)
                            .changed();
                    }
                });
            if ui
                .add_enabled(!is_start, egui::Button::new("Start Here"))
                .on_hover_text("Entities start in this state")
                .clicked()
            {
                animator.start = edited.name.clone();
                changed = true;
            }
            delete = ui
                .add_enabled(animator.states.len() > 1, egui::Button::new("Delete State"))
                .on_hover_text("With its transitions")
                .clicked();
        });
        if delete {
            animator.states.remove(index);
            animator
                .transitions
                .retain(|transition| transition.from != state.name && transition.to != state.name);
            if animator.start == state.name {
                animator.start = animator.states[0].name.clone();
            }
            self.selected = None;
            return true;
        }
        if edited.name != state.name {
            // Renamed: its transitions and the start follow
            for transition in &mut animator.transitions {
                for end in [&mut transition.from, &mut transition.to] {
                    if *end == state.name {
                        *end = edited.name.clone();
                    }
                }
            }
            if animator.start == state.name {
                animator.start = edited.name.clone();
            }
        }
        animator.states[index] = edited.clone();
        if edit_clip {
            let entity = gui_state
                .scene_manager
                .as_mut()
                .and_then(|manager| manager.get_scene_mut(scene_id))
                .and_then(|scene| scene.get_entity_mut(entity_id).ok());
            if let Some(entity) = entity {
                let _ = entity.set_or_create_attribute(
                    CLIP_ATTRIBUTE,
                    AttributeValue::String(edited.clip.clone()),
                );
                gui_state.commit_change();
                gui_state.show_timeline = true;
            }
        }
        changed
    }

    fn transition_editor(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        let Some(animator) = &mut self.animator else {
            return false;
        };
        let names: Vec<String> = animator
            .states
            .iter()
            .map(|state| state.name.clone())
            .collect();
        let count = animator.transitions.len();
        let Some(transition) = animator.transitions.get_mut(index) else {
            return false;
        };
        let mut changed = false;
        let mut delete = false;
        let mut moved = None;
        ui.horizontal(|ui| {
            ui.label("From");
            egui::ComboBox::from_id_salt("transition from")
                .selected_text(if transition.from == ANY_STATE {
                    "any state".to_string()
                } else {
                    transition.from.clone()
                })
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(&mut transition.from, ANY_STATE.to_string(), "any state")
                        .changed();
                    for name in &names {
                        changed |= ui
                            .selectable_value(&mut transition.from, name.clone(), name)
                            .changed();
                    }
                });
            ui.label("to");
            egui::ComboBox::from_id_salt("transition to")
                .selected_text(transition.to.clone())
                .show_ui(ui, |ui| {
                    for name in &names {
                        changed |= ui
                            .selectable_value(&mut transition.to, name.clone(), name)
                            .changed();
                    }
                });
            ui.label("Blend");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut transition.blend)
                        .range(0.0..=10.0)
                        .speed(0.01)
                        .suffix(" s"),
                )
                .on_hover_text("Seconds the next state's clip blends in over")
                .changed();
            changed |= ui
                .checkbox(&mut transition.at_end, "At end")
                .on_hover_text("Only once the state's clip has ended (gone around, if it loops)")
                .changed();
            changed |= ui
                .checkbox(&mut transition.consume, "Consume")
                .on_hover_text("Taken, it sets the Boolean attributes its conditions want true back to false (triggers)")
                .changed();
        });
        ui.horizontal(|ui| {
            ui.label(format!("Tried {} of {}", index + 1, count));
            if ui
                .add_enabled(index > 0, egui::Button::new("⏶"))
                .on_hover_text("Try it earlier")
                .clicked()
            {
                moved = Some(index - 1);
            }
            if ui
                .add_enabled(index + 1 < count, egui::Button::new("⏷"))
                .on_hover_text("Try it later")
                .clicked()
            {
                moved = Some(index + 1);
            }
            delete = ui.button("Delete Transition").clicked();
        });
        ui.label("When (one condition a line, all must hold: grounded, !grounded, speed > 10, mode == run):");
        let typed = ui
            .add(
                egui::TextEdit::multiline(&mut self.conditions)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            )
            .changed();
        let lines: Vec<String> = self
            .conditions
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect();
        let problems: Vec<String> = lines
            .iter()
            .filter_map(|line| Condition::parse(line).err())
            .collect();
        for problem in &problems {
            ui.colored_label(ui.visuals().warn_fg_color, problem);
        }
        // Saved once every line reads
        if typed && problems.is_empty() && transition.when != lines {
            transition.when = lines;
            changed = true;
        }
        if delete {
            animator.transitions.remove(index);
            self.selected = None;
            return true;
        }
        if let Some(to) = moved {
            animator.transitions.swap(index, to);
            self.selected = Some(Selection::Transition(to));
            return true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_arrows_leave_boxes_at_their_edges() {
        let center = egui::pos2(100.0, 100.0);
        assert_eq!(
            box_edge(center, egui::pos2(300.0, 100.0)),
            egui::pos2(160.0, 100.0)
        );
        assert_eq!(
            box_edge(center, egui::pos2(100.0, 0.0)),
            egui::pos2(100.0, 83.0)
        );
        assert_eq!(box_edge(center, center), center);
        let a = egui::pos2(0.0, 0.0);
        let b = egui::pos2(10.0, 0.0);
        assert_eq!(distance_to_segment(egui::pos2(5.0, 3.0), a, b), 3.0);
        assert_eq!(distance_to_segment(egui::pos2(14.0, 3.0), a, b), 5.0);
    }
}

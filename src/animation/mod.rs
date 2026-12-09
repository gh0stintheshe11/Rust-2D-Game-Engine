//! Keyframe animation: clips, files whose tracks move an entity's attributes
//! (and its children's, for cutout characters) through keyframes over time,
//! with named events along the way; the player running them; and state
//! machines ([`Animator`]) choosing which clip an entity plays by its
//! attributes, blending from one to the next.
//!
//! As with sprite sheet animations, the state lives in attributes, so the
//! inspector shows it and scenes, scripts and the editor drive it alike:
//!
//! - `clip` (String): the clip file, project-relative
//!   (`"assets/animations/walk.anim"`); empty or missing, nothing plays
//! - `clip_time` (Float): seconds into it; made and advanced by
//!   [`advance_clips`], set to 0 to start over
//! - `clip_speed` (Float, default 1): how fast it plays; 0 holds it
//! - `clip_loop` (Boolean): whether it starts over at its end; the clip's
//!   own `looping` without it
//!
//! A clip file is JSON:
//!
//! ```json
//! {
//!   "length": 1.0,
//!   "looping": true,
//!   "tracks": [
//!     {"target": "arm", "attribute": "rotation", "keys": [
//!       {"time": 0.0, "value": -20, "ease": "sine_in_out"},
//!       {"time": 0.5, "value": 20, "ease": "sine_in_out"},
//!       {"time": 1.0, "value": -20}
//!     ]}
//!   ],
//!   "events": [{"time": 0.5, "name": "step"}]
//! }
//! ```

mod animator;
mod ease;

pub use animator::{
    ANIMATOR_ATTRIBUTE, ANIMATOR_EXTENSION, ANIMATOR_STATE, ANY_STATE, Animator, AnimatorState,
    Animators, Condition, Transition,
};
pub use ease::{EASES, Ease};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::render::parse_rgba;
use crate::scene::{AttributeValue, Entity, Scene};

/// The attribute naming the clip an entity plays.
pub const CLIP_ATTRIBUTE: &str = "clip";
/// Seconds into the clip.
pub const CLIP_TIME: &str = "clip_time";
/// How fast it plays.
pub const CLIP_SPEED: &str = "clip_speed";
/// Whether it loops.
pub const CLIP_LOOP: &str = "clip_loop";
/// The extension of clip files.
pub const CLIP_EXTENSION: &str = "anim";
/// The event a clip that doesn't loop sends when it reaches its end.
pub const FINISHED_EVENT: &str = "finished";
/// The interpolation holding a key's value until the next key.
pub const STEP: &str = "step";

/// Longest a clip lasts, in seconds.
const MAX_LENGTH: f32 = 3600.0;

/// How often clip files are checked for changes while they play.
const CHECK_INTERVAL: Duration = Duration::from_millis(500);

/// A clip: tracks of keyframes, and events, over `length` seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimationClip {
    /// Seconds it lasts.
    pub length: f32,
    /// It starts over at its end (unless the entity's `clip_loop` says
    /// otherwise).
    #[serde(default)]
    pub looping: bool,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<ClipEvent>,
}

/// An attribute's keyframes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Whose attribute: empty for the entity playing the clip; else a
    /// child's name, or names down through children (`"arm/hand"`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    pub attribute: String,
    /// In time order.
    pub keys: Vec<Keyframe>,
}

/// A value an attribute has at a time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub time: f32,
    pub value: KeyValue,
    /// How the value goes from this key to the next: an ease of [`EASES`]
    /// (linear without one), or [`STEP`] (it holds until the next key).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<String>,
}

/// A keyframe's value, by the attribute types it fits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum KeyValue {
    /// Float and Integer attributes (rounded).
    Number(f32),
    /// Vector2 attributes.
    Vector([f32; 2]),
    Boolean(bool),
    /// String attributes: colors (`"#rrggbb"`, `"#rrggbbaa"`) blend from
    /// key to key; other text holds until the next key.
    Text(String),
}

/// A name a clip sends at a time, to its entity's scripts
/// (`on_animation_event`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipEvent {
    pub time: f32,
    pub name: String,
}

/// How a key's value goes to the next one's.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Interpolation {
    Step,
    Ease(Ease),
}

fn interpolation(name: Option<&str>) -> Option<Interpolation> {
    match name {
        None => Some(Interpolation::Ease(Ease::Linear)),
        Some(STEP) => Some(Interpolation::Step),
        Some(name) => Ease::parse(name).map(Interpolation::Ease),
    }
}

impl AnimationClip {
    /// An empty clip, `length` seconds long.
    pub fn new(length: f32) -> Self {
        Self {
            length,
            looping: false,
            tracks: Vec::new(),
            events: Vec::new(),
        }
    }

    /// A clip from its file's text, checked: finite times within its
    /// length, known eases; keys and events are put in time order.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let mut clip: Self = serde_json::from_str(text).map_err(|error| error.to_string())?;
        clip.check()?;
        Ok(clip)
    }

    /// The clip as its file's text.
    pub fn to_json(&self) -> String {
        // Plain data: serializing can't fail
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Check it, and put keys and events in time order.
    pub fn check(&mut self) -> Result<(), String> {
        if !(self.length.is_finite() && self.length >= 0.0 && self.length <= MAX_LENGTH) {
            return Err(format!(
                "length must be from 0 to {} seconds, got {}",
                MAX_LENGTH, self.length
            ));
        }
        let time = |time: f32, what: &str| {
            if time.is_finite() && time >= 0.0 && time <= self.length {
                Ok(())
            } else {
                Err(format!(
                    "{} is at {} seconds, outside the clip (0 to {})",
                    what, time, self.length
                ))
            }
        };
        for track in &mut self.tracks {
            if track.attribute.trim().is_empty() {
                return Err("a track has no attribute".to_string());
            }
            for key in &track.keys {
                time(key.time, &format!("a key of {}", track.attribute))?;
                if interpolation(key.ease.as_deref()).is_none() {
                    return Err(format!(
                        "unknown ease {:?} in {} (expected step or one of {})",
                        key.ease.as_deref().unwrap_or_default(),
                        track.attribute,
                        EASES
                            .iter()
                            .map(|(_, name)| *name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
            track.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        }
        for event in &self.events {
            time(event.time, &format!("event {}", event.name))?;
        }
        self.events.sort_by(|a, b| a.time.total_cmp(&b.time));
        Ok(())
    }

    /// The clip in a file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
        Self::from_json(&text)
    }

    /// Write the clip to a file.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        std::fs::write(path, self.to_json()).map_err(|error| error.to_string())
    }

    /// The names of the events in `[from, to)` seconds, in order; `to` past
    /// the end wraps around when `looping` (at most once around), and with
    /// `ends` (a clip that doesn't loop reaching its end) events at the end
    /// count.
    fn events_between(&self, from: f32, to: f32, looping: bool, ends: bool) -> Vec<&str> {
        let within = |low: f32, high: f32, closed: bool| {
            self.events
                .iter()
                .filter(move |event| {
                    event.time >= low && (event.time < high || (closed && event.time <= high))
                })
                .map(|event| event.name.as_str())
        };
        if looping && to >= self.length && self.length > 0.0 {
            let rest = (to - self.length).min(from);
            within(from, self.length, false)
                .chain(within(0.0, rest, false))
                .collect()
        } else {
            within(from, to, ends).collect()
        }
    }
}

impl Track {
    /// The track's value `time` seconds into the clip: its first key's
    /// before that key, its last one's after the last; `None` without keys.
    pub fn sample(&self, time: f32) -> Option<KeyValue> {
        let first = self.keys.first()?;
        if time <= first.time {
            return Some(first.value.clone());
        }
        let index = self.keys.partition_point(|key| key.time <= time) - 1;
        let key = &self.keys[index];
        let Some(next) = self.keys.get(index + 1) else {
            return Some(key.value.clone());
        };
        let span = next.time - key.time;
        if span <= 0.0 {
            return Some(next.value.clone());
        }
        let t = f64::from((time - key.time) / span);
        Some(match interpolation(key.ease.as_deref()) {
            Some(Interpolation::Ease(ease)) => blend(&key.value, &next.value, ease.apply(t) as f32),
            _ => key.value.clone(),
        })
    }
}

/// The value `t` of the way from `from` to `to` (an ease may take `t` past
/// 0 or 1): numbers and vectors along a line, colors channel by channel,
/// anything else (or values of different kinds) `from`'s.
fn blend(from: &KeyValue, to: &KeyValue, t: f32) -> KeyValue {
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    match (from, to) {
        (KeyValue::Number(a), KeyValue::Number(b)) => KeyValue::Number(lerp(*a, *b)),
        (KeyValue::Vector(a), KeyValue::Vector(b)) => {
            KeyValue::Vector([lerp(a[0], b[0]), lerp(a[1], b[1])])
        }
        (KeyValue::Text(a), KeyValue::Text(b)) => match (parse_rgba(a), parse_rgba(b)) {
            (Ok(a), Ok(b)) => {
                let channel = |i: usize| {
                    lerp(f32::from(a[i]), f32::from(b[i]))
                        .round()
                        .clamp(0.0, 255.0) as u8
                };
                KeyValue::Text(format!(
                    "#{:02x}{:02x}{:02x}{:02x}",
                    channel(0),
                    channel(1),
                    channel(2),
                    channel(3)
                ))
            }
            _ => from.clone(),
        },
        _ => from.clone(),
    }
}

/// A key value as an attribute value of the type `like` has (its own
/// type's without one); `None` when it doesn't fit that type.
fn attribute_value(value: &KeyValue, like: Option<&AttributeValue>) -> Option<AttributeValue> {
    Some(match (value, like) {
        (KeyValue::Number(n), None | Some(AttributeValue::Float(_))) => AttributeValue::Float(*n),
        (KeyValue::Number(n), Some(AttributeValue::Integer(_))) => {
            AttributeValue::Integer(n.round().clamp(i32::MIN as f32, i32::MAX as f32) as i32)
        }
        (KeyValue::Vector([x, y]), None | Some(AttributeValue::Vector2(..))) => {
            AttributeValue::Vector2(*x, *y)
        }
        (KeyValue::Boolean(b), None | Some(AttributeValue::Boolean(_))) => {
            AttributeValue::Boolean(*b)
        }
        (KeyValue::Text(text), None | Some(AttributeValue::String(_))) => {
            AttributeValue::String(text.clone())
        }
        _ => return None,
    })
}

/// A key value as an attribute's current value would be, to key it.
pub fn key_value(value: &AttributeValue) -> KeyValue {
    match value {
        AttributeValue::Integer(n) => KeyValue::Number(*n as f32),
        AttributeValue::Float(n) => KeyValue::Number(*n),
        AttributeValue::Vector2(x, y) => KeyValue::Vector([*x, *y]),
        AttributeValue::Boolean(b) => KeyValue::Boolean(*b),
        AttributeValue::String(text) => KeyValue::Text(text.clone()),
    }
}

/// Entities by parent and name: what tracks' targets name.
struct Children(HashMap<Uuid, Vec<(String, Uuid)>>);

impl Children {
    fn of(scene: &Scene) -> Self {
        let mut children: HashMap<Uuid, Vec<(String, Uuid)>> = HashMap::new();
        for (id, entity) in &scene.entities {
            if let Some(parent) = entity.parent {
                children
                    .entry(parent)
                    .or_default()
                    .push((entity.name.clone(), *id));
            }
        }
        Self(children)
    }

    /// The entity `path` names down from `entity` (itself when empty).
    fn find(&self, entity: Uuid, path: &str) -> Option<Uuid> {
        let mut current = entity;
        for name in path.split('/').filter(|name| !name.is_empty()) {
            current = self
                .0
                .get(&current)?
                .iter()
                .find(|(child, _)| child == name)
                .map(|(_, id)| *id)?;
        }
        Some(current)
    }
}

/// What posing entities did: the entities whose `x` or `y` moved (their
/// physics bodies follow), and problems (a target or an attribute that
/// doesn't fit), worded for the console.
#[derive(Debug, Default, PartialEq)]
pub struct Posed {
    pub moved: Vec<Uuid>,
    pub problems: Vec<String>,
}

/// Put `entity` (and the children its tracks name) where `clip` has them
/// `time` seconds in.
pub fn pose(scene: &mut Scene, entity: Uuid, clip: &AnimationClip, time: f32) -> Posed {
    let children = Children::of(scene);
    let mut posed = Posed::default();
    pose_with(scene, &children, entity, clip, time, &mut posed);
    posed
}

fn pose_with(
    scene: &mut Scene,
    children: &Children,
    entity: Uuid,
    clip: &AnimationClip,
    time: f32,
    posed: &mut Posed,
) {
    for track in &clip.tracks {
        let Some(value) = track.sample(time) else {
            continue;
        };
        let Some(target) = children.find(entity, &track.target) else {
            posed.problems.push(format!(
                "no child \"{}\" to animate {}",
                track.target, track.attribute
            ));
            continue;
        };
        let Ok(target_entity) = scene.get_entity_mut(target) else {
            continue;
        };
        if write(target_entity, &track.attribute, &value, &mut posed.problems)
            && matches!(track.attribute.as_str(), "x" | "y")
            && !posed.moved.contains(&target)
        {
            posed.moved.push(target);
        }
    }
}

/// Write a key value into an entity's attribute (made when it hasn't
/// one); whether it changed.
fn write(entity: &mut Entity, name: &str, value: &KeyValue, problems: &mut Vec<String>) -> bool {
    let current = entity
        .attribute(name)
        .map(|attribute| (attribute.id, attribute.value.clone()));
    let Some(new) = attribute_value(value, current.as_ref().map(|(_, value)| value)) else {
        problems.push(format!(
            "'{}': {} isn't the type its keys are ({:?})",
            entity.name, name, value
        ));
        return false;
    };
    match current {
        Some((_, old)) if old == new => false,
        Some((id, _)) => entity.modify_attribute(id, None, None, Some(new)).is_ok(),
        None => entity.set_or_create_attribute(name, new).is_ok(),
    }
}

/// What a frame of clips sent: an entity's clip reached an event.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationEvent {
    pub entity: Uuid,
    /// The entity's `clip`, as it names the clip.
    pub clip: String,
    pub name: String,
}

/// What [`advance_clips`] did in a frame.
#[derive(Debug, Default, PartialEq)]
pub struct ClipFrame {
    /// Events reached, in order.
    pub events: Vec<AnimationEvent>,
    /// Entities whose `x` or `y` moved: their physics bodies follow.
    pub moved: Vec<Uuid>,
    /// How fast the playing clips move their entities' own `x` and `y`
    /// (units per second of game time, over the next frame if it takes as
    /// long as this one; `None` for an axis a clip doesn't move), for
    /// their bodies to move along at (`PhysicsEngine::drive`).
    pub velocities: Vec<(Uuid, [Option<f32>; 2])>,
    /// Clips that can't be read, targets missing, ...: report them once.
    pub problems: Vec<String>,
}

/// A clip file as last read.
struct LoadedClip {
    clip: Result<Arc<AnimationClip>, String>,
    modified: Option<SystemTime>,
    checked: Instant,
}

/// The clip files entities play, read once and again when they change.
#[derive(Default)]
pub struct ClipLibrary {
    clips: HashMap<PathBuf, LoadedClip>,
}

impl ClipLibrary {
    /// The clip in a file, read when first asked for and again when the
    /// file changed (checked every half second).
    pub fn get(&mut self, path: &Path) -> Result<Arc<AnimationClip>, String> {
        let now = Instant::now();
        let modified = |path: &Path| {
            std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
        };
        let read = |path: &Path| AnimationClip::load(path).map(Arc::new);
        match self.clips.get_mut(path) {
            Some(loaded) => {
                if now.duration_since(loaded.checked) >= CHECK_INTERVAL {
                    loaded.checked = now;
                    let changed = modified(path);
                    if changed != loaded.modified {
                        loaded.modified = changed;
                        loaded.clip = read(path);
                    }
                }
                loaded.clip.clone()
            }
            None => {
                let loaded = LoadedClip {
                    modified: modified(path),
                    clip: read(path),
                    checked: now,
                };
                let clip = loaded.clip.clone();
                self.clips.insert(path.to_path_buf(), loaded);
                clip
            }
        }
    }

    /// Forget every clip: they're read again.
    pub fn clear(&mut self) {
        self.clips.clear();
    }
}

/// Play the clips of a scene's entities for `dt` seconds (see the module
/// documentation): each entity with a `clip` moves its `clip_time` on and
/// is posed there, sending the events it passed. `resolve` gives the file
/// of a `clip` attribute's path.
pub fn advance_clips(
    scene: &mut Scene,
    dt: f32,
    library: &mut ClipLibrary,
    mut resolve: impl FnMut(&str) -> PathBuf,
) -> ClipFrame {
    let mut frame = ClipFrame::default();
    let playing: Vec<(Uuid, String)> = scene
        .entities
        .values()
        .filter(|entity| scene.is_active(entity))
        .filter_map(|entity| {
            let clip = entity.get_string(CLIP_ATTRIBUTE)?.trim();
            (!clip.is_empty()).then(|| (entity.id, clip.to_string()))
        })
        .collect();
    if playing.is_empty() {
        return frame;
    }
    let children = Children::of(scene);
    let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
    for (id, name) in playing {
        let clip = match library.get(&resolve(&name)) {
            Ok(clip) => clip,
            Err(error) => {
                frame
                    .problems
                    .push(format!("Clip \"{}\" not played: {}", name, error));
                continue;
            }
        };
        let Ok(entity) = scene.get_entity_mut(id) else {
            continue;
        };
        let speed = entity
            .get_float(CLIP_SPEED)
            .filter(|speed| speed.is_finite())
            .unwrap_or(1.0)
            .max(0.0);
        let looping = entity.get_bool(CLIP_LOOP).unwrap_or(clip.looping);
        let started = entity.get_float(CLIP_TIME).is_none();
        let before = entity
            .get_float(CLIP_TIME)
            .filter(|time| time.is_finite())
            .unwrap_or(0.0)
            .clamp(0.0, clip.length);
        // Where it gets to, unwrapped: the events on the way are sent
        let to = before + dt * speed;
        let (after, ends) = if to < clip.length {
            (to, false)
        } else if looping && clip.length > 0.0 {
            (to % clip.length, false)
        } else {
            (clip.length, before < clip.length || started)
        };
        let reached = clip.events_between(before, if looping { to } else { after }, looping, ends);
        frame
            .events
            .extend(reached.into_iter().map(|event| AnimationEvent {
                entity: id,
                clip: name.clone(),
                name: event.to_string(),
            }));
        if ends {
            frame.events.push(AnimationEvent {
                entity: id,
                clip: name.clone(),
                name: FINISHED_EVENT.to_string(),
            });
        }
        let _ = entity.set_or_create_attribute(CLIP_TIME, AttributeValue::Float(after));
        // Where the next frame takes the entity, if it's as long as this
        // one: at the end of a loop, its end (not around to its start)
        if dt > 0.0 {
            let ahead = if after + dt * speed <= clip.length {
                after + dt * speed
            } else {
                clip.length
            };
            let velocity = ["x", "y"].map(|axis| {
                let track = clip
                    .tracks
                    .iter()
                    .find(|track| track.target.is_empty() && track.attribute == axis)?;
                match (track.sample(after)?, track.sample(ahead)?) {
                    (KeyValue::Number(now), KeyValue::Number(next)) => Some((next - now) / dt),
                    _ => None,
                }
            });
            if velocity != [None, None] {
                frame.velocities.push((id, velocity));
            }
        }
        let mut posed = Posed::default();
        pose_with(scene, &children, id, &clip, after, &mut posed);
        for moved in posed.moved {
            if !frame.moved.contains(&moved) {
                frame.moved.push(moved);
            }
        }
        frame.problems.extend(
            posed
                .problems
                .into_iter()
                .map(|problem| format!("Clip \"{}\": {}", name, problem)),
        );
    }
    frame
}

#[cfg(test)]
mod tests;

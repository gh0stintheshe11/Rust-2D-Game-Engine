//! Animation state machines ("animators"): files naming an entity's states,
//! the clip each plays, and the transitions between them, taken when the
//! entity's attributes say; the next state's clip blends in over the last
//! one's.
//!
//! An entity with an `animator` attribute (the file, project-relative) is
//! in one of its states, which its `animator_state` attribute names: the
//! animator writes it, and a script setting it sends the entity there. A
//! state plays its clip through the entity's `clip` attributes, which the
//! animator sets as it enters the state (see [`advance_clips`]). Each frame,
//! before the clips play, the first transition from the entity's state (or
//! from any state, `*`) whose conditions all hold is taken. Conditions test
//! the entity's attributes, which scripts set: `grounded`, `!grounded`,
//! `speed > 10`, `mode == "run"` (see [`Condition`]).
//!
//! ```json
//! {
//!   "start": "idle",
//!   "states": [
//!     {"name": "idle", "clip": "assets/animations/idle.anim"},
//!     {"name": "run", "clip": "assets/animations/run.anim", "speed": 1.5},
//!     {"name": "jump", "clip": "assets/animations/jump.anim", "loop": false}
//!   ],
//!   "transitions": [
//!     {"from": "idle", "to": "run", "when": ["speed > 10"], "blend": 0.15},
//!     {"from": "run", "to": "idle", "when": ["speed <= 10"], "blend": 0.15},
//!     {"from": "*", "to": "jump", "when": ["jump"], "consume": true},
//!     {"from": "jump", "to": "idle", "at_end": true, "blend": 0.1}
//!   ]
//! }
//! ```

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    AnimationClip, CHECK_INTERVAL, CLIP_ATTRIBUTE, CLIP_LOOP, CLIP_SPEED, CLIP_TIME, Children,
    ClipFrame, ClipLibrary, FINISHED_EVENT, KeyValue, STEP, advance_clips, blend, key_value, write,
};
use crate::scene::{AttributeValue, Entity, Scene};

/// The attribute naming the animator file an entity's states come from.
pub const ANIMATOR_ATTRIBUTE: &str = "animator";
/// The attribute naming the state an entity is in: the animator writes it,
/// and a script setting it sends the entity to that state.
pub const ANIMATOR_STATE: &str = "animator_state";
/// The extension of animator files.
pub const ANIMATOR_EXTENSION: &str = "animator";
/// The `from` of transitions taken from any state.
pub const ANY_STATE: &str = "*";

/// Longest blend, in seconds.
const MAX_BLEND: f32 = 60.0;

/// A state machine: states, each playing a clip, and the transitions
/// between them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Animator {
    /// The state an entity starts in (unless its `animator_state` names
    /// another).
    pub start: String,
    /// Seconds the clip of a state a script sends the entity to (setting
    /// `animator_state`) blends in over.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blend: f32,
    pub states: Vec<AnimatorState>,
    /// In the order they're tried: the first that can be taken is.
    #[serde(default)]
    pub transitions: Vec<Transition>,
}

/// A state: the clip an entity plays while in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimatorState {
    pub name: String,
    /// The clip file, project-relative; empty, the entity holds still.
    #[serde(default)]
    pub clip: String,
    /// How fast the clip plays.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub speed: f32,
    /// Whether the clip starts over at its end; the clip's own `looping`
    /// without it.
    #[serde(rename = "loop", default, skip_serializing_if = "Option::is_none")]
    pub looping: Option<bool>,
    /// Where the editor draws it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 2]>,
}

/// A way from a state (or from any, [`ANY_STATE`]) to another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub from: String,
    pub to: String,
    /// Conditions on the entity's attributes, all of which must hold (see
    /// [`Condition`]); none, it's taken as soon as it can be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<String>,
    /// Only once the state's clip has reached its end (a clip that loops:
    /// once it has gone around).
    #[serde(default, skip_serializing_if = "is_false")]
    pub at_end: bool,
    /// Seconds the next state's clip blends in over.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blend: f32,
    /// Taken, it sets the Boolean attributes its conditions want true back
    /// to false: triggers, which a script sets for one transition.
    #[serde(default, skip_serializing_if = "is_false")]
    pub consume: bool,
}

fn one() -> f32 {
    1.0
}

fn is_one(value: &f32) -> bool {
    *value == 1.0
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Animator {
    /// An animator with one state, `start`, playing `clip`.
    pub fn new(start: &str, clip: &str) -> Self {
        Self {
            start: start.to_string(),
            blend: 0.0,
            states: vec![AnimatorState {
                name: start.to_string(),
                clip: clip.to_string(),
                speed: 1.0,
                looping: None,
                position: None,
            }],
            transitions: Vec::new(),
        }
    }

    /// An animator from its file's text, checked.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let animator: Self = serde_json::from_str(text).map_err(|error| error.to_string())?;
        animator.check()?;
        Ok(animator)
    }

    /// The animator as its file's text.
    pub fn to_json(&self) -> String {
        // Plain data: serializing can't fail
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The animator in a file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
        Self::from_json(&text)
    }

    /// Write the animator to a file.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        std::fs::write(path, self.to_json()).map_err(|error| error.to_string())
    }

    /// The state with this name.
    pub fn state(&self, name: &str) -> Option<&AnimatorState> {
        self.states.iter().find(|state| state.name == name)
    }

    /// Check it: states with names, each once; a start state; transitions
    /// between states (or from any) with conditions that read; speeds and
    /// blends that are numbers, not below 0.
    pub fn check(&self) -> Result<(), String> {
        self.conditions().map(|_| ())
    }

    /// Each transition's conditions, read; the animator checked.
    fn conditions(&self) -> Result<Vec<Vec<Condition>>, String> {
        let mut names = HashSet::new();
        for state in &self.states {
            if state.name.trim().is_empty() || state.name == ANY_STATE {
                return Err(format!("a state can't be named {:?}", state.name));
            }
            if !names.insert(state.name.as_str()) {
                return Err(format!("two states are named {:?}", state.name));
            }
            if !(state.speed.is_finite() && state.speed >= 0.0) {
                return Err(format!(
                    "state {}: its speed must be 0 or more, got {}",
                    state.name, state.speed
                ));
            }
        }
        if self.state(&self.start).is_none() {
            return Err(format!("no state {:?} to start in", self.start));
        }
        let blend = |blend: f32, what: &str| {
            if blend.is_finite() && (0.0..=MAX_BLEND).contains(&blend) {
                Ok(())
            } else {
                Err(format!(
                    "{}: a blend must be from 0 to {} seconds, got {}",
                    what, MAX_BLEND, blend
                ))
            }
        };
        blend(self.blend, "the animator")?;
        self.transitions
            .iter()
            .map(|transition| {
                let what = format!(
                    "the transition from {} to {}",
                    transition.from, transition.to
                );
                if transition.from != ANY_STATE && self.state(&transition.from).is_none() {
                    return Err(format!("{}: no state {:?}", what, transition.from));
                }
                if self.state(&transition.to).is_none() {
                    return Err(format!("{}: no state {:?}", what, transition.to));
                }
                blend(transition.blend, &what)?;
                transition
                    .when
                    .iter()
                    .map(|condition| {
                        Condition::parse(condition).map_err(|error| format!("{}: {}", what, error))
                    })
                    .collect()
            })
            .collect()
    }
}

/// A test of one of an entity's attributes, as transitions' `when` writes
/// them:
///
/// - `grounded`: a Boolean that's true, a number that isn't 0, text that
///   isn't empty; `!grounded`: the opposite
/// - `speed > 10`, with `<`, `<=`, `>`, `>=`, `==` or `!=` and a number
/// - `mode == "run"` (or `mode == run`), `grounded != true`: text and
///   `true` or `false`, with `==` or `!=`
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub attribute: String,
    test: Test,
}

#[derive(Clone, Debug, PartialEq)]
enum Test {
    /// Whether the attribute is set (true, not 0, not empty)
    Set(bool),
    Compare(Compare, Operand),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Compare {
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Equal,
    NotEqual,
}

#[derive(Clone, Debug, PartialEq)]
enum Operand {
    Number(f32),
    Boolean(bool),
    Text(String),
}

impl Condition {
    /// A condition from its text (see [`Condition`]).
    pub fn parse(text: &str) -> Result<Self, String> {
        const OPERATORS: [(&str, Compare); 6] = [
            ("<=", Compare::LessOrEqual),
            (">=", Compare::GreaterOrEqual),
            ("==", Compare::Equal),
            ("!=", Compare::NotEqual),
            ("<", Compare::Less),
            (">", Compare::Greater),
        ];
        let text = text.trim();
        // The first operator, the longer of two at one place
        let operator = OPERATORS
            .iter()
            .filter_map(|(symbol, compare)| Some((text.find(symbol)?, *symbol, *compare)))
            .min_by_key(|(at, symbol, _)| (*at, std::cmp::Reverse(symbol.len())));
        let (attribute, test) = match operator {
            Some((at, symbol, compare)) => {
                let value = text[at + symbol.len()..].trim();
                let operand = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"')
                {
                    Operand::Text(value[1..value.len() - 1].to_string())
                } else if value == "true" || value == "false" {
                    Operand::Boolean(value == "true")
                } else if let Ok(number) = value.parse::<f32>()
                    && number.is_finite()
                {
                    Operand::Number(number)
                } else if is_name(value) {
                    Operand::Text(value.to_string())
                } else {
                    return Err(format!(
                        "{:?}: no value to compare with after {}",
                        text, symbol
                    ));
                };
                if !matches!(operand, Operand::Number(_))
                    && !matches!(compare, Compare::Equal | Compare::NotEqual)
                {
                    return Err(format!(
                        "{:?}: text and true or false compare only with == and !=",
                        text
                    ));
                }
                (text[..at].trim(), Test::Compare(compare, operand))
            }
            None => match text.strip_prefix('!') {
                Some(rest) => (rest.trim(), Test::Set(false)),
                None => (text, Test::Set(true)),
            },
        };
        if !is_name(attribute) {
            return Err(format!(
                "{:?}: {:?} isn't an attribute's name",
                text, attribute
            ));
        }
        Ok(Self {
            attribute: attribute.to_string(),
            test,
        })
    }

    /// Whether the condition holds for `entity`; why it can't be tested
    /// (the attribute missing, or of another type than it compares with).
    pub fn holds(&self, entity: &Entity) -> Result<bool, String> {
        let Some(attribute) = entity.attribute(&self.attribute) else {
            return Err(format!("no attribute {}", self.attribute));
        };
        let value = &attribute.value;
        let wrong = |kind: &str| Err(format!("{} isn't {}", self.attribute, kind));
        match &self.test {
            Test::Set(want) => Ok(is_set(value) == *want),
            Test::Compare(compare, Operand::Number(number)) => {
                let actual = match value {
                    AttributeValue::Float(value) => *value,
                    AttributeValue::Integer(value) => *value as f32,
                    _ => return wrong("a number"),
                };
                Ok(match compare {
                    Compare::Less => actual < *number,
                    Compare::LessOrEqual => actual <= *number,
                    Compare::Greater => actual > *number,
                    Compare::GreaterOrEqual => actual >= *number,
                    Compare::Equal => actual == *number,
                    Compare::NotEqual => actual != *number,
                })
            }
            Test::Compare(compare, Operand::Boolean(want)) => match value {
                AttributeValue::Boolean(actual) => {
                    Ok((actual == want) == (*compare == Compare::Equal))
                }
                _ => wrong("true or false"),
            },
            Test::Compare(compare, Operand::Text(want)) => match value {
                AttributeValue::String(actual) => {
                    Ok((actual == want) == (*compare == Compare::Equal))
                }
                _ => wrong("text"),
            },
        }
    }

    /// A trigger: the condition wants a Boolean attribute true.
    fn wants_true(&self) -> bool {
        matches!(
            self.test,
            Test::Set(true) | Test::Compare(Compare::Equal, Operand::Boolean(true))
        )
    }
}

/// A name of an attribute: letters, digits and `_`, not starting with a
/// digit.
fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// Whether a value is set: true, not 0, not empty.
fn is_set(value: &AttributeValue) -> bool {
    match value {
        AttributeValue::Boolean(value) => *value,
        AttributeValue::Float(value) => *value != 0.0,
        AttributeValue::Integer(value) => *value != 0,
        AttributeValue::String(value) => !value.is_empty(),
        AttributeValue::Vector2(x, y) => *x != 0.0 || *y != 0.0,
    }
}

/// An animator file as last read, its conditions read.
struct LoadedAnimator {
    animator: Result<Arc<Compiled>, String>,
    modified: Option<SystemTime>,
    checked: Instant,
}

/// An animator and its transitions' conditions, read.
struct Compiled {
    animator: Animator,
    conditions: Vec<Vec<Condition>>,
}

/// Where an entity is in its animator.
struct Running {
    /// The animator file
    file: PathBuf,
    state: String,
    /// The state's clip has reached its end (gone around, for one that
    /// loops) since the entity entered it: what `at_end` waits for
    ended: bool,
    blend: Option<Blend>,
}

/// The last state's clip, blending out as the new one blends in.
struct Blend {
    /// The last clip, where it is in it, how fast it plays and whether it
    /// loops
    from: Option<(Arc<AnimationClip>, f32, f32, bool)>,
    /// The values the new clip's tracks move, when the blend began: where
    /// they blend from when the last clip doesn't move them
    start: HashMap<(Uuid, String), KeyValue>,
    elapsed: f32,
    duration: f32,
}

/// What choosing a frame's states works with: the clips, how project paths
/// resolve, the scene's children by name, and the problems found.
struct Frame<'a, R> {
    clips: &'a mut ClipLibrary,
    resolve: &'a mut R,
    children: &'a Children,
    problems: &'a mut Vec<String>,
}

/// The animators entities play: their files, read once and again when
/// they change, and where each entity is in its own.
#[derive(Default)]
pub struct Animators {
    files: HashMap<PathBuf, LoadedAnimator>,
    running: HashMap<Uuid, Running>,
}

impl Animators {
    /// Forget everything: a game starts, and the files are read again.
    pub fn clear(&mut self) {
        self.files.clear();
        self.running.clear();
    }

    /// The state an entity is in, while its animator plays.
    pub fn state(&self, entity: Uuid) -> Option<&str> {
        self.running
            .get(&entity)
            .map(|running| running.state.as_str())
    }

    /// The animator in a file, read when first asked for and again when
    /// the file changed (checked every half second).
    fn get(&mut self, path: &Path) -> Result<Arc<Compiled>, String> {
        let now = Instant::now();
        let modified = |path: &Path| {
            std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
        };
        let read = |path: &Path| {
            let animator = Animator::load(path)?;
            let conditions = animator.conditions()?;
            Ok(Arc::new(Compiled {
                animator,
                conditions,
            }))
        };
        match self.files.get_mut(path) {
            Some(loaded) => {
                if now.duration_since(loaded.checked) >= CHECK_INTERVAL {
                    loaded.checked = now;
                    let changed = modified(path);
                    if changed != loaded.modified {
                        loaded.modified = changed;
                        loaded.animator = read(path);
                    }
                }
                loaded.animator.clone()
            }
            None => {
                let loaded = LoadedAnimator {
                    modified: modified(path),
                    animator: read(path),
                    checked: now,
                };
                let animator = loaded.animator.clone();
                self.files.insert(path.to_path_buf(), loaded);
                animator
            }
        }
    }

    /// Play a scene's animators and clips for `dt` seconds: entities with
    /// an `animator` go to the state its transitions (or a script) say,
    /// clips play (see [`advance_clips`]), and the clips of states just
    /// entered blend in over the last ones. `resolve` gives the file a
    /// project-relative path names.
    pub fn advance(
        &mut self,
        scene: &mut Scene,
        dt: f32,
        clips: &mut ClipLibrary,
        mut resolve: impl FnMut(&str) -> PathBuf,
    ) -> ClipFrame {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let animated: Vec<(Uuid, String)> = scene
            .entities
            .values()
            .filter(|entity| scene.is_active(entity))
            .filter_map(|entity| {
                let file = entity.get_string(ANIMATOR_ATTRIBUTE)?.trim();
                (!file.is_empty()).then(|| (entity.id, file.to_string()))
            })
            .collect();
        let present: HashSet<Uuid> = animated.iter().map(|(id, _)| *id).collect();
        self.running.retain(|id, _| present.contains(id));
        if animated.is_empty() {
            return advance_clips(scene, dt, clips, resolve);
        }
        let children = Children::of(scene);
        let mut problems = Vec::new();
        for (id, name) in &animated {
            let path = resolve(name);
            match self.get(&path) {
                Ok(compiled) => {
                    let mut frame = Frame {
                        clips: &mut *clips,
                        resolve: &mut resolve,
                        children: &children,
                        problems: &mut problems,
                    };
                    self.choose_state(scene, (*id, &path), &compiled, &mut frame);
                }
                Err(error) => {
                    problems.push(format!("Animator \"{}\" not played: {}", name, error));
                    self.running.remove(id);
                }
            }
        }

        let mut frame = advance_clips(scene, dt, clips, &mut resolve);

        // A state's clip that ends (or goes around) lets at_end transitions
        // be taken
        for (id, running) in &mut self.running {
            if frame
                .events
                .iter()
                .any(|event| event.entity == *id && event.name == FINISHED_EVENT)
            {
                running.ended = true;
            }
        }
        let wrapped: Vec<Uuid> = self
            .running
            .iter()
            .filter(|(id, running)| {
                !running.ended
                    && scene
                        .entities
                        .get(*id)
                        .is_some_and(|entity| wrapped_around(entity, dt, clips, &mut resolve))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in wrapped {
            if let Some(running) = self.running.get_mut(&id) {
                running.ended = true;
            }
        }

        // Blends: the new clip's values, from the last clip's (or theirs
        // when the blend began)
        for (id, running) in &mut self.running {
            let Some(blending) = &mut running.blend else {
                continue;
            };
            blending.elapsed += dt;
            if blending.duration <= 0.0 || blending.elapsed >= blending.duration {
                running.blend = None;
                continue;
            }
            let weight = blending.elapsed / blending.duration;
            if let Some((clip, time, speed, looping)) = &mut blending.from {
                *time += dt * *speed;
                *time = if *looping && clip.length > 0.0 {
                    *time % clip.length
                } else {
                    time.min(clip.length)
                };
            }
            let Some(clip) = scene
                .entities
                .get(id)
                .and_then(|entity| entity.get_string(CLIP_ATTRIBUTE))
                .filter(|clip| !clip.trim().is_empty())
                .map(&mut resolve)
                .and_then(|path| clips.get(&path).ok())
            else {
                continue;
            };
            for track in &clip.tracks {
                // Held values (sprite frames) don't blend: they change at once
                if track
                    .keys
                    .iter()
                    .all(|key| key.ease.as_deref() == Some(STEP))
                {
                    continue;
                }
                let Some(target) = children.find(*id, &track.target) else {
                    continue;
                };
                let from = blending
                    .from
                    .as_ref()
                    .and_then(|(last, time, ..)| {
                        last.tracks
                            .iter()
                            .find(|old| {
                                old.target == track.target && old.attribute == track.attribute
                            })?
                            .sample(*time)
                    })
                    .or_else(|| {
                        blending
                            .start
                            .get(&(target, track.attribute.clone()))
                            .cloned()
                    });
                let Some(from) = from else {
                    continue;
                };
                let Some(entity) = scene.entities.get_mut(&target) else {
                    continue;
                };
                let Some(to) = entity
                    .attribute(&track.attribute)
                    .map(|attribute| key_value(&attribute.value))
                else {
                    continue;
                };
                let mixed = blend(&from, &to, weight);
                if write(entity, &track.attribute, &mixed, &mut problems)
                    && matches!(track.attribute.as_str(), "x" | "y")
                    && !frame.moved.contains(&target)
                {
                    frame.moved.push(target);
                }
            }
        }
        frame.problems.extend(problems);
        frame
    }

    /// Before the clips play: send the entity where a script said (its
    /// `animator_state`) or where the first transition that can be taken
    /// goes; an entity new to its animator starts in its start state.
    fn choose_state<R: FnMut(&str) -> PathBuf>(
        &mut self,
        scene: &mut Scene,
        (id, path): (Uuid, &Path),
        compiled: &Compiled,
        frame: &mut Frame<R>,
    ) {
        let problems = &mut *frame.problems;
        let animator = &compiled.animator;
        let Some(entity) = scene.entities.get(&id) else {
            return;
        };
        let named = entity.get_string(ANIMATOR_STATE).map(str::to_string);
        let running = self
            .running
            .get(&id)
            .filter(|running| running.file == path && animator.state(&running.state).is_some());
        let (to, blend) = match running {
            // New to it (or its state is gone from the file): where its
            // animator_state says, or the start
            None => {
                let start = named
                    .filter(|name| animator.state(name).is_some())
                    .unwrap_or_else(|| animator.start.clone());
                (start, 0.0)
            }
            Some(running) => match named.filter(|name| *name != running.state) {
                Some(name) if animator.state(&name).is_some() => (name, animator.blend),
                Some(name) => {
                    problems.push(format!(
                        "'{}': no state {:?} in its animator",
                        entity.name, name
                    ));
                    let state = running.state.clone();
                    if let Ok(entity) = scene.get_entity_mut(id) {
                        let _ = entity
                            .set_or_create_attribute(ANIMATOR_STATE, AttributeValue::String(state));
                    }
                    return;
                }
                None => {
                    let Some((index, transition)) =
                        animator
                            .transitions
                            .iter()
                            .enumerate()
                            .find(|(index, transition)| {
                                let from_here = transition.from == running.state
                                    || (transition.from == ANY_STATE
                                        && transition.to != running.state);
                                from_here
                                    && (running.ended || !transition.at_end)
                                    && compiled.conditions[*index].iter().all(|condition| {
                                        condition.holds(entity).unwrap_or_else(|problem| {
                                            problems.push(format!(
                                                "'{}': {} for {} -> {}",
                                                entity.name,
                                                problem,
                                                transition.from,
                                                transition.to
                                            ));
                                            false
                                        })
                                    })
                            })
                    else {
                        return;
                    };
                    if transition.consume
                        && let Ok(entity) = scene.get_entity_mut(id)
                    {
                        for condition in &compiled.conditions[index] {
                            if condition.wants_true()
                                && entity.get_bool(&condition.attribute).is_some()
                            {
                                let _ = entity.set_or_create_attribute(
                                    &condition.attribute,
                                    AttributeValue::Boolean(false),
                                );
                            }
                        }
                    }
                    (transition.to.clone(), transition.blend)
                }
            },
        };
        self.enter(scene, (id, path), animator, (&to, blend), frame);
    }

    /// Send an entity to a state: it plays the state's clip from its
    /// start, blending in over `blend` seconds from the clip it played.
    fn enter<R: FnMut(&str) -> PathBuf>(
        &mut self,
        scene: &mut Scene,
        (id, path): (Uuid, &Path),
        animator: &Animator,
        (name, blend): (&str, f32),
        frame: &mut Frame<R>,
    ) {
        let Some(state) = animator.state(name) else {
            return;
        };
        let Frame {
            clips,
            resolve,
            children,
            problems,
        } = frame;
        let clip = (!state.clip.trim().is_empty())
            .then(|| match clips.get(&resolve(&state.clip)) {
                Ok(clip) => Some(clip),
                Err(error) => {
                    problems.push(format!(
                        "Clip \"{}\" of state {} not played: {}",
                        state.clip, state.name, error
                    ));
                    None
                }
            })
            .flatten();
        let Some(entity) = scene.entities.get(&id) else {
            return;
        };
        let blending = (blend > 0.0).then(|| {
            // The clip playing now, where it is
            let from = entity
                .get_string(CLIP_ATTRIBUTE)
                .filter(|clip| !clip.trim().is_empty())
                .and_then(|last| clips.get(&resolve(last)).ok())
                .map(|last| {
                    let time = entity.get_float(CLIP_TIME).unwrap_or(0.0);
                    let speed = entity.get_float(CLIP_SPEED).unwrap_or(1.0).max(0.0);
                    let looping = entity.get_bool(CLIP_LOOP).unwrap_or(last.looping);
                    (last, time, speed, looping)
                });
            let start = clip
                .iter()
                .flat_map(|clip| &clip.tracks)
                .filter_map(|track| {
                    let target = children.find(id, &track.target)?;
                    let value = scene.entities.get(&target)?.attribute(&track.attribute)?;
                    Some(((target, track.attribute.clone()), key_value(&value.value)))
                })
                .collect();
            Blend {
                from,
                start,
                elapsed: 0.0,
                duration: blend,
            }
        });
        let Ok(entity) = scene.get_entity_mut(id) else {
            return;
        };
        // From its start: without a time, the clip starts, sending the
        // events at its start
        if let Some(time) = entity.attribute(CLIP_TIME).map(|attribute| attribute.id) {
            let _ = entity.delete_attribute(time);
        }
        let looping = state
            .looping
            .or_else(|| clip.as_ref().map(|clip| clip.looping))
            .unwrap_or(false);
        for (attribute, value) in [
            (CLIP_ATTRIBUTE, AttributeValue::String(state.clip.clone())),
            (CLIP_SPEED, AttributeValue::Float(state.speed)),
            (CLIP_LOOP, AttributeValue::Boolean(looping)),
            (ANIMATOR_STATE, AttributeValue::String(state.name.clone())),
        ] {
            if let Err(error) = entity.set_or_create_attribute(attribute, value) {
                problems.push(format!("'{}': {}", entity.name, error));
            }
        }
        self.running.insert(
            id,
            Running {
                file: path.to_path_buf(),
                state: state.name.clone(),
                ended: false,
                blend: blending,
            },
        );
    }
}

/// Whether the clip an entity plays (one that loops) went around in the
/// frame that just played: its time is less than a frame's worth.
fn wrapped_around(
    entity: &Entity,
    dt: f32,
    clips: &mut ClipLibrary,
    resolve: &mut impl FnMut(&str) -> PathBuf,
) -> bool {
    if !entity.get_bool(CLIP_LOOP).unwrap_or(false) || dt <= 0.0 {
        return false;
    }
    let (Some(time), Some(clip)) = (
        entity.get_float(CLIP_TIME),
        entity
            .get_string(CLIP_ATTRIBUTE)
            .filter(|clip| !clip.trim().is_empty())
            .and_then(|clip| clips.get(&resolve(clip)).ok()),
    ) else {
        return false;
    };
    let speed = entity.get_float(CLIP_SPEED).unwrap_or(1.0).max(0.0);
    clip.length > 0.0 && speed > 0.0 && time < dt * speed && dt * speed < clip.length
}

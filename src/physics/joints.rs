//! Joints: bodies held to each other, or to the world, by hinges, sliders,
//! ropes, springs and welds; made from entities' `joint` attributes or by
//! scripts.

use super::{PhysicsEngine, attr_bool, attr_float};
use crate::logger::LOGGER;
use crate::scene::{AttributeValue, Entity, MAX_HIERARCHY_DEPTH, Scene, entity_size};
use rapier2d::prelude::*;
use uuid::Uuid;

/// How firmly a motor drives its joint toward its speed (rapier's velocity
/// motor factor): it gets there within a few steps, as far as its force
/// allows, and under a load falls behind by about the load's acceleration
/// divided by this (a lift against a gravity of 1500 by 1.5 units per
/// second).
const MOTOR_FACTOR: f32 = 1000.0;

/// A spring's stiffness when none is given: how strongly it pulls back, per
/// world unit stretched, whatever the bodies weigh.
pub const DEFAULT_SPRING_STIFFNESS: f32 = 40.0;

/// A spring's damping when none is given: how much it calms down.
pub const DEFAULT_SPRING_DAMPING: f32 = 2.0;

/// The shortest a rope or a spring can be, in world units.
const MIN_JOINT_LENGTH: f32 = 0.01;

/// How far a limit given on one side only leaves the other: degrees for a
/// hinge, world units for a slider.
const NO_LIMIT: f32 = 1.0e6;

/// How a joint holds two bodies together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JointKind {
    /// Turns around a point: a door, a wheel, a pendulum
    Hinge,
    /// Moves along a line, without turning: a lift, a piston
    Slider,
    /// Never farther apart than its length: a rope, a chain
    Rope,
    /// Pulled back toward its length, bouncing: a spring, a bungee
    Spring,
    /// Glued together where they are
    Weld,
}

impl JointKind {
    /// Every kind, in the order the docs list them.
    pub const ALL: [JointKind; 5] = [
        JointKind::Hinge,
        JointKind::Slider,
        JointKind::Rope,
        JointKind::Spring,
        JointKind::Weld,
    ];

    /// Its name in the `joint` attribute and in scripts.
    pub fn name(self) -> &'static str {
        match self {
            JointKind::Hinge => "hinge",
            JointKind::Slider => "slider",
            JointKind::Rope => "rope",
            JointKind::Spring => "spring",
            JointKind::Weld => "weld",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// Whether it has limits and a motor: hinges and sliders.
    pub fn has_motor(self) -> bool {
        matches!(self, JointKind::Hinge | JointKind::Slider)
    }

    /// Whether its ends are apart: ropes and springs. The others' ends meet.
    pub fn has_length(self) -> bool {
        matches!(self, JointKind::Rope | JointKind::Spring)
    }
}

/// Where a joint is and how it holds. Positions are in world units, angles
/// in degrees (turning clockwise on screen, as `rotation`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointSpec {
    pub kind: JointKind,
    /// Where it is on the entity, from its top-left corner (as if the
    /// entity weren't turned); `None` along an axis: its middle
    pub anchor: [Option<f32>; 2],
    /// A rope's or a spring's other end, from this end along the world's
    /// axes, as the bodies are placed; the other kinds' ends meet
    pub offset: (f32, f32),
    /// A rope's longest length or a spring's rest length; `None`: the
    /// distance between its ends
    pub length: Option<f32>,
    /// How far a hinge turns (degrees) or a slider moves (along its
    /// direction) from where it starts: `[min, max]`, `None` for no limit
    pub limits: [Option<f32>; 2],
    /// The direction a slider moves along: 0 to the right, 90 down
    pub angle: f32,
    /// A hinge's motor speed (degrees per second) or a slider's (world units
    /// per second)
    pub motor_speed: Option<f32>,
    /// The most force (or torque) its motor uses; `None`: as much as needed
    pub motor_force: Option<f32>,
    /// A spring's stiffness: how strongly it pulls back per unit stretched,
    /// whatever the bodies weigh
    pub stiffness: f32,
    /// A spring's damping: how much it calms down
    pub damping: f32,
    /// Whether the joined bodies collide with each other
    pub collide: bool,
}

impl JointSpec {
    /// A joint of this kind with the defaults: at the entity's middle, a
    /// rope's or a spring's other end there too, no limits nor motor, and
    /// the joined bodies passing through each other.
    pub fn new(kind: JointKind) -> Self {
        Self {
            kind,
            anchor: [None, None],
            offset: (0.0, 0.0),
            length: None,
            limits: [None, None],
            angle: 0.0,
            motor_speed: None,
            motor_force: None,
            stiffness: DEFAULT_SPRING_STIFFNESS,
            damping: DEFAULT_SPRING_DAMPING,
            collide: false,
        }
    }

    /// The joint an entity's attributes ask for, and the name of the entity
    /// it's joined to (empty for the world); `None` without a `joint`
    /// attribute (or with an empty one).
    pub fn from_entity(entity: &Entity) -> Result<Option<(Self, String)>, String> {
        let kind = match entity.attribute("joint").map(|a| &a.value) {
            None => return Ok(None),
            Some(AttributeValue::String(name)) if name.trim().is_empty() => return Ok(None),
            Some(AttributeValue::String(name)) => {
                JointKind::from_name(name.trim()).ok_or_else(|| unknown_kind(&entity.name, name))?
            }
            Some(_) => return Err(unknown_kind(&entity.name, "a non-text value")),
        };
        let float = |name: &str| {
            entity
                .attribute(name)
                .map(|_| attr_float(entity, name, f32::NAN))
                .filter(|value| value.is_finite())
        };
        let mut spec = Self::new(kind);
        spec.anchor = [float("joint_x"), float("joint_y")];
        spec.offset = (
            float("joint_to_x").unwrap_or(0.0),
            float("joint_to_y").unwrap_or(0.0),
        );
        spec.length = float("joint_length");
        spec.limits = [float("joint_min"), float("joint_max")];
        spec.angle = float("joint_angle").unwrap_or(0.0);
        spec.motor_speed = float("joint_motor_speed");
        spec.motor_force = float("joint_motor_force");
        spec.stiffness = float("joint_stiffness").unwrap_or(DEFAULT_SPRING_STIFFNESS);
        spec.damping = float("joint_damping").unwrap_or(DEFAULT_SPRING_DAMPING);
        spec.collide = attr_bool(entity, "joint_collide", false);
        spec.check()
            .map_err(|e| format!("'{}': {}", entity.name, e))?;
        let to = match entity.attribute("joint_to").map(|a| &a.value) {
            Some(AttributeValue::String(name)) => name.trim().to_string(),
            _ => String::new(),
        };
        Ok(Some((spec, to)))
    }

    /// Why these settings can't make a joint, if they can't.
    pub fn check(&self) -> Result<(), String> {
        let numbers = [
            self.offset.0,
            self.offset.1,
            self.angle,
            self.stiffness,
            self.damping,
        ];
        let optional = self
            .anchor
            .iter()
            .chain(&self.limits)
            .chain([&self.length, &self.motor_speed, &self.motor_force])
            .flatten();
        if numbers
            .iter()
            .chain(optional)
            .any(|value| !value.is_finite())
        {
            return Err("a joint's numbers must be finite".to_string());
        }
        if self.length.is_some_and(|length| length < 0.0) {
            return Err("a joint's length can't be negative".to_string());
        }
        if let [Some(min), Some(max)] = self.limits
            && min > max
        {
            return Err(format!(
                "a joint's limits go from the smaller to the larger, got {} to {}",
                min, max
            ));
        }
        if self.motor_force.is_some_and(|force| force < 0.0) {
            return Err("a joint motor's force can't be negative".to_string());
        }
        if self.stiffness < 0.0 || self.damping < 0.0 {
            return Err("a spring's stiffness and damping can't be negative".to_string());
        }
        Ok(())
    }
}

fn unknown_kind(entity: &str, value: &str) -> String {
    format!(
        "'{}': unknown joint {:?}: hinge, slider, rope, spring or weld",
        entity, value
    )
}

/// A joint the engine made, and what it holds.
pub(super) struct JointRecord {
    pub(super) handle: ImpulseJointHandle,
    pub(super) entity: Uuid,
    pub(super) other: Option<Uuid>,
    pub(super) kind: JointKind,
}

/// A joint's two ends in the world, for debug outlines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointOutline {
    pub kind: JointKind,
    /// The end on the entity, and the other one (on the entity it's joined
    /// to, or in the world)
    pub ends: [(f32, f32); 2],
}

impl PhysicsEngine {
    /// Join an entity's body to another's, or with `None` to the world,
    /// where they are now; returns the joint's id. Fails without a body for
    /// either, for an entity joined to itself, or for settings
    /// [`JointSpec::check`] refuses.
    pub fn add_joint(
        &mut self,
        entity: Uuid,
        other: Option<Uuid>,
        spec: &JointSpec,
    ) -> Result<u64, String> {
        spec.check()?;
        if other == Some(entity) {
            return Err("an entity can't be joined to itself".to_string());
        }
        let info = self
            .bodies
            .get(&entity)
            .ok_or("the entity has no physics body")?;
        let (body2, half2) = (info.body, info.half_extents);
        let body1 = match other {
            Some(other) => {
                self.bodies
                    .get(&other)
                    .ok_or("the entity it's joined to has no physics body")?
                    .body
            }
            None => self.world_anchor(),
        };
        let pose2 = *self
            .world
            .bodies
            .get(body2)
            .ok_or("the entity has no physics body")?
            .position();
        let pose1 = *self
            .world
            .bodies
            .get(body1)
            .ok_or("the entity it's joined to has no physics body")?
            .position();

        let local2 = Vector::new(
            spec.anchor[0].unwrap_or(half2.0) - half2.0,
            spec.anchor[1].unwrap_or(half2.1) - half2.1,
        );
        let end2 = pose2.transform_point(local2);
        let end1 = if spec.kind.has_length() {
            end2 + Vector::new(spec.offset.0, spec.offset.1)
        } else {
            end2
        };
        let local1 = pose1.inverse_transform_point(end1);
        let length = spec
            .length
            .unwrap_or_else(|| (end1 - end2).length())
            .max(MIN_JOINT_LENGTH);
        let mut joint: GenericJoint = match spec.kind {
            JointKind::Hinge => RevoluteJointBuilder::new()
                .local_anchor1(local1)
                .local_anchor2(local2)
                .build()
                .into(),
            JointKind::Slider => {
                // The direction in each body's frame, as they're turned now
                let radians = spec.angle.to_radians();
                let direction = Vector::new(radians.cos(), radians.sin());
                let mut slider = PrismaticJointBuilder::new(direction)
                    .local_anchor1(local1)
                    .local_anchor2(local2)
                    .build();
                slider.set_local_axis1(pose1.rotation.inverse() * direction);
                slider.set_local_axis2(pose2.rotation.inverse() * direction);
                slider.into()
            }
            JointKind::Rope => RopeJointBuilder::new(length)
                .local_anchor1(local1)
                .local_anchor2(local2)
                .build()
                .into(),
            JointKind::Spring => SpringJointBuilder::new(length, spec.stiffness, spec.damping)
                .spring_model(MotorModel::AccelerationBased)
                .local_anchor1(local1)
                .local_anchor2(local2)
                .build()
                .into(),
            JointKind::Weld => FixedJointBuilder::new()
                .local_anchor1(local1)
                .local_anchor2(local2)
                .build()
                .into(),
        };
        if matches!(spec.kind, JointKind::Hinge | JointKind::Weld) {
            // The joint's frames turned as the bodies are, so a hinge starts
            // at 0° and a weld keeps them turned as they are
            joint.local_frame2.rotation = pose2.rotation.inverse() * pose1.rotation;
        }
        joint.set_contacts_enabled(spec.collide);
        if spec.kind.has_motor() {
            let [min, max] = spec.limits;
            if min.is_some() || max.is_some() {
                let (min, max) = (min.unwrap_or(-NO_LIMIT), max.unwrap_or(NO_LIMIT));
                match spec.kind {
                    JointKind::Hinge => {
                        joint.set_limits(JointAxis::AngX, [min.to_radians(), max.to_radians()])
                    }
                    _ => joint.set_limits(JointAxis::LinX, [min, max]),
                };
            }
            if let Some(speed) = spec.motor_speed {
                set_motor(&mut joint, spec.kind, speed, spec.motor_force);
            }
        }
        let handle = self.world.insert_impulse_joint(body1, body2, joint);
        self.world.wake_up(body2, true);
        self.next_joint += 1;
        let id = self.next_joint;
        self.joints.insert(
            id,
            JointRecord {
                handle,
                entity,
                other,
                kind: spec.kind,
            },
        );
        Ok(id)
    }

    /// Take a joint away (cut the rope); returns whether there was one.
    pub fn remove_joint(&mut self, joint: u64) -> bool {
        let Some(record) = self.joints.remove(&joint) else {
            return false;
        };
        self.attribute_joints.retain(|_, made| *made != joint);
        self.world.remove_impulse_joint(record.handle);
        if let Some(info) = self.bodies.get(&record.entity) {
            self.world.wake_up(info.body, true);
        }
        true
    }

    /// Drive a hinge's or a slider's motor at `speed` (degrees or world
    /// units per second; 0 holds it still), with at most `force` (`None`: as
    /// much as needed). Returns whether the joint exists; fails for a kind
    /// without a motor or numbers that aren't finite or are negative.
    pub fn set_joint_motor(
        &mut self,
        joint: u64,
        speed: f32,
        force: Option<f32>,
    ) -> Result<bool, String> {
        if !speed.is_finite() || force.is_some_and(|force| !force.is_finite() || force < 0.0) {
            return Err("a motor's speed must be finite, its force finite and positive".into());
        }
        let Some(record) = self.joints.get(&joint) else {
            return Ok(false);
        };
        if !record.kind.has_motor() {
            return Err(format!("a {} has no motor", record.kind.name()));
        }
        let kind = record.kind;
        let Some(joint) = self.world.impulse_joints.get_mut(record.handle, true) else {
            return Ok(false);
        };
        set_motor(&mut joint.data, kind, speed, force);
        Ok(true)
    }

    /// The joint an entity's `joint` attributes made, if it was made.
    pub fn entity_joint(&self, entity: Uuid) -> Option<u64> {
        self.attribute_joints.get(&entity).copied()
    }

    /// A joint's ends in the world: on its entity, and the other one.
    pub fn joint_ends(&self, joint: u64) -> Option<[(f32, f32); 2]> {
        let record = self.joints.get(&joint)?;
        let joint = self.world.impulse_joints.get(record.handle)?;
        let end = |body: RigidBodyHandle, frame: &Pose| {
            let pose = self.world.bodies.get(body)?.position();
            let point = pose.transform_point(frame.translation);
            Some((point.x, point.y))
        };
        Some([
            end(joint.body2(), &joint.data.local_frame2)?,
            end(joint.body1(), &joint.data.local_frame1)?,
        ])
    }

    /// Every joint's ends, for debug outlines, in the order they were made.
    pub fn joint_outlines(&self) -> Vec<JointOutline> {
        let mut ids: Vec<u64> = self.joints.keys().copied().collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter_map(|id| {
                Some(JointOutline {
                    kind: self.joints.get(&id)?.kind,
                    ends: self.joint_ends(id)?,
                })
            })
            .collect()
    }

    /// Make the joints the `joint` attributes of the entities `ids` ask
    /// for, those not made yet whose entities have bodies, joined to the
    /// entity `joint_to` names (see [`joint_target`]) or to the world.
    /// Problems (an unknown kind, no entity of that name, one without a
    /// body) go to the console, once each.
    pub fn connect_joints(&mut self, scene: &Scene, ids: &[Uuid]) {
        for id in ids {
            if self.attribute_joints.contains_key(id) || !self.bodies.contains_key(id) {
                continue;
            }
            let Some(entity) = scene.entities.get(id) else {
                continue;
            };
            let (spec, to) = match JointSpec::from_entity(entity) {
                Ok(Some(found)) => found,
                Ok(None) => continue,
                Err(problem) => {
                    self.report(problem);
                    continue;
                }
            };
            let other = if to.is_empty() {
                None
            } else {
                match joint_target(scene, entity, &to) {
                    Some(other) => Some(other),
                    None => {
                        self.report(format!(
                            "'{}': joint_to: no entity named '{}'",
                            entity.name, to
                        ));
                        continue;
                    }
                }
            };
            match self.add_joint(*id, other, &spec) {
                Ok(joint) => {
                    self.attribute_joints.insert(*id, joint);
                }
                Err(problem) => self.report(format!("'{}': {}", entity.name, problem)),
            }
        }
    }

    /// Forget the joints of an entity whose body went (rapier took them
    /// with it).
    pub(super) fn forget_joints(&mut self, entity: Uuid) {
        let gone: Vec<u64> = self
            .joints
            .iter()
            .filter(|(_, record)| record.entity == entity || record.other == Some(entity))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            // Rapier removed it with the body
            self.joints.remove(&id);
            self.attribute_joints.retain(|_, made| *made != id);
        }
    }

    /// The fixed body without colliders at the world's origin that joints
    /// hold bodies to the world with, made the first time.
    fn world_anchor(&mut self) -> RigidBodyHandle {
        if let Some(anchor) = self.world_anchor
            && self.world.bodies.contains(anchor)
        {
            return anchor;
        }
        let anchor = self.world.insert_body(RigidBodyBuilder::fixed().build());
        self.world_anchor = Some(anchor);
        anchor
    }

    fn report(&mut self, problem: String) {
        if self.reported_problems.insert(problem.clone()) {
            LOGGER.warning(problem);
        }
    }
}

fn set_motor(joint: &mut GenericJoint, kind: JointKind, speed: f32, force: Option<f32>) {
    let (axis, speed) = match kind {
        JointKind::Hinge => (JointAxis::AngX, speed.to_radians()),
        JointKind::Slider => (JointAxis::LinX, speed),
        _ => return,
    };
    joint.set_motor_velocity(axis, speed, MOTOR_FACTOR);
    joint.set_motor_max_force(axis, force.unwrap_or(f32::MAX));
}

/// Where the joint an entity's attributes ask for goes, as the scene is
/// laid out (before it plays, in the editor): its ends, and the middle of
/// the entity it's joined to (`None` for the world). `None` without a
/// `joint` attribute, or with one that can't make a joint.
pub fn planned_joint(scene: &Scene, entity: &Entity) -> Option<(JointOutline, Option<(f32, f32)>)> {
    let (spec, to) = JointSpec::from_entity(entity).ok()??;
    let middle_of = |entity: &Entity| {
        let world = scene.world_transform_of(entity);
        let (width, height) = entity_size(entity).unwrap_or((0.0, 0.0));
        (
            (world.x + width / 2.0, world.y + height / 2.0),
            world.rotation,
            (width, height),
        )
    };
    let (middle, rotation, size) = middle_of(entity);
    // The anchor, from the middle, turned with the entity
    let local = (
        spec.anchor[0].unwrap_or(size.0 / 2.0) - size.0 / 2.0,
        spec.anchor[1].unwrap_or(size.1 / 2.0) - size.1 / 2.0,
    );
    let (sin, cos) = rotation.to_radians().sin_cos();
    let end = (
        middle.0 + local.0 * cos - local.1 * sin,
        middle.1 + local.0 * sin + local.1 * cos,
    );
    let other_end = if spec.kind.has_length() {
        (end.0 + spec.offset.0, end.1 + spec.offset.1)
    } else {
        end
    };
    let joined = if to.is_empty() {
        None
    } else {
        let other = scene.entities.get(&joint_target(scene, entity, &to)?)?;
        Some(middle_of(other).0)
    };
    Some((
        JointOutline {
            kind: spec.kind,
            ends: [end, other_end],
        },
        joined,
    ))
}

/// The entity a `joint_to` name stands for: the nearest above `entity` with
/// that name (its parent, theirs, ...), or else one under its topmost
/// parent, or else any in the scene; never `entity` itself. So the copies
/// of a prefab (`spawn`) join among themselves.
pub fn joint_target(scene: &Scene, entity: &Entity, name: &str) -> Option<Uuid> {
    let mut top = entity.id;
    let mut current = entity.parent;
    for _ in 0..=MAX_HIERARCHY_DEPTH {
        let Some(id) = current else {
            break;
        };
        let parent = scene.entities.get(&id)?;
        if parent.name == name {
            return Some(id);
        }
        top = id;
        current = parent.parent;
    }
    let named = |id: &Uuid| {
        *id != entity.id
            && scene
                .entities
                .get(id)
                .is_some_and(|other| other.name == name)
    };
    if top != entity.id
        && let Some(found) = scene.subtree(top).into_iter().find(named)
    {
        return Some(found);
    }
    scene.entities.keys().copied().find(|id| named(id))
}

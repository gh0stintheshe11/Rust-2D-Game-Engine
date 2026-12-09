//! 2D physics: a rapier2d world mirroring the scene's physics entities.
//!
//! Coordinates are screen-space pixels with +Y pointing down. An entity's
//! `x`/`y` attributes are the top-left corner of its sprite; its rigid body
//! is centered on the sprite (or on the explicit collider size), so bodies
//! rotate around the sprite's center like the renderer does.

use crate::logger::LOGGER;
use crate::scene::{
    AttributeType, AttributeValue, Entity, Scene, TileCollision, Tilemap, WorldTransform,
    entity_size,
};
use rapier2d::math::{IVector, Pose};
use rapier2d::parry::shape::{Compound, CompoundFlags};
use rapier2d::prelude::*;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

mod character;
mod joints;

pub use character::{CharacterState, DEFAULT_GROUND_SNAP, DEFAULT_MAX_SLOPE, Touch};
pub use joints::{
    DEFAULT_SPRING_DAMPING, DEFAULT_SPRING_STIFFNESS, JointKind, JointOutline, JointSpec,
    joint_target, planned_joint,
};

/// Global gravity of a new world (and after [`PhysicsEngine::cleanup`]).
pub const DEFAULT_GRAVITY: (f32, f32) = (0.0, 50.0);

/// Default fixed simulation step, in seconds.
pub const DEFAULT_TIME_STEP: f32 = 1.0 / 60.0;

/// Default `gravity_strength` of a `creates_gravity` entity: the attraction
/// it exerts is `strength / distance²` (px/s²), i.e. 50 px/s² at 100 px.
pub const DEFAULT_GRAVITY_FIELD_STRENGTH: f32 = 500_000.0;

/// Gravity fields treat closer bodies as being this far away, so the
/// attraction stays finite when two bodies overlap.
const MIN_GRAVITY_FIELD_DISTANCE: f32 = 10.0;

/// A one-way platform holds bodies whose contact with it points at most
/// this far (radians) from straight up: landing on its corner counts too.
const ONE_WAY_ALLOWED_ANGLE: f32 = std::f32::consts::FRAC_PI_4;

/// The contact state rapier's `update_as_oneway_platform` keeps in a
/// manifold's `user_data` for "refused until the bodies are apart": a body
/// that dropped through a platform isn't popped back on top when it stops
/// dropping while still inside.
const ONE_WAY_REFUSED: u32 = 2;

/// Where a ray first hits a collider (see [`PhysicsEngine::raycast`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub entity_id: Uuid,
    /// World position of the hit.
    pub point: (f32, f32),
    /// Distance from the ray's start to the hit.
    pub distance: f32,
    /// The surface's normal where it's hit, of length 1, pointing out of
    /// it: `(0, -1)` on top of flat ground (+y is down), tilted on a slope.
    /// `(0, 0)` for a ray that starts inside the collider (or on it).
    pub normal: (f32, f32),
}

/// How much of a `rounded` collider's shorter side the radius of its
/// corners is (see the `collider_shape` attribute).
pub const ROUNDED_CORNER_FRACTION: f32 = 0.25;

/// Shape of a collider, for debug drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColliderShape {
    Circle,
    Rectangle,
    /// A rectangle with corners rounded by [`ROUNDED_CORNER_FRACTION`] of
    /// its shorter side
    RoundedRectangle,
    /// A tilemap's slope tile, of this kind, filling the outline's
    /// rectangle as its cell (see [`TileCollision::shape`])
    Slope(TileCollision),
}

/// World-space outline of one collider, for debug drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColliderOutline {
    pub center: (f32, f32),
    /// Width and height; circles report their diameter for both.
    pub size: (f32, f32),
    /// Rotation around `center`, in radians.
    pub rotation: f32,
    pub shape: ColliderShape,
    /// A trigger zone (`is_sensor`), which reports overlaps without blocking.
    pub is_sensor: bool,
    /// A one-way platform (a tilemap's one-way tile), solid only from above.
    pub one_way: bool,
}

/// What a query for the entities in a place looks at: colliders, except
/// trigger zones unless `sensors`, and `exclude`'s (the entity asking,
/// say).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QueryOptions {
    pub sensors: bool,
    pub exclude: Option<Uuid>,
}

/// Where and how an entity's body is made.
#[derive(Clone, Copy, Debug)]
struct Placement {
    /// Where the entity is in the world
    world: WorldTransform,
    /// Taken along by its parent (see `BodyInfo::carried`)
    carried: bool,
    enabled: bool,
}

/// Bookkeeping for one entity mirrored into the physics world.
struct BodyInfo {
    body: RigidBodyHandle,
    collider: Option<ColliderHandle>,
    /// A tilemap's one-way tiles, apart from its solid ones (`collider`)
    one_way_collider: Option<ColliderHandle>,
    /// A tilemap's voxels in `collider` and in `one_way_collider`: a
    /// collider left without any goes
    voxel_counts: [usize; 2],
    /// A tilemap with slopes: the cells and kinds of the parts of the
    /// compound `collider` (see `TileShapes`), for outlines. Empty
    /// otherwise.
    tile_parts: Vec<TilePart>,
    /// A tilemap's tile size, in world units
    tile_size: (f32, f32),
    /// Offset from the entity's `x`/`y` (sprite top-left) to the body origin.
    half_extents: (f32, f32),
    /// Fixed bodies never move by themselves; nothing to write back.
    is_fixed: bool,
    /// Taken along by its parent: a fixed or kinematic child, made a
    /// position-based kinematic body that goes where its parents take it
    /// before every step (see `carry_bodies`)
    carried: bool,
    /// A kinematic body (moved by its velocity, not by forces)
    kinematic: bool,
    /// A carried kinematic body's velocity relative to its parent, and its
    /// angular velocity: what `set_velocity` and `set_angular_velocity` set
    carried_motion: (Vector, f32),
    /// Dynamic bodies that may rotate write their angle back to `rotation`.
    writes_rotation: bool,
    /// Pulled by `creates_gravity` fields.
    affected_by_gravity: bool,
    /// Optional `position` Vector2 attribute, kept in sync with `x`/`y`.
    position_attr: Option<Uuid>,
    /// A character (`is_character`): a position-based kinematic body moved
    /// before every step by its velocity and gravity (see `character.rs`)
    character: Option<character::Character>,
}

impl BodyInfo {
    /// The body's colliders: at most one, except for a tilemap with solid
    /// and one-way tiles.
    fn colliders(&self) -> impl Iterator<Item = ColliderHandle> + use<> {
        self.collider.into_iter().chain(self.one_way_collider)
    }
}

/// A tile of a tilemap's shape: its cell, and how it collides.
type TilePart = ((i32, i32), TileCollision);

/// A tilemap's tiles by how they collide (see
/// [`PhysicsEngine::add_tilemap`]); none without `has_collision`. A
/// trigger zone has no side to land on: its one-way tiles are part of the
/// zone, like its solid ones.
struct TileShapes {
    /// A tile's size, in world units
    tile: Vector,
    /// The cells of solid tiles
    solid: Vec<IVector>,
    /// The cells of one-way tiles
    one_way: Vec<IVector>,
    /// The cells of slopes, and which slope each is
    slopes: Vec<TilePart>,
}

impl TileShapes {
    fn of(entity: &Entity, tilemap: &Tilemap) -> Self {
        let mut shapes = TileShapes {
            tile: Vector::new(tilemap.tile_size.0 as f32, tilemap.tile_size.1 as f32),
            solid: Vec::new(),
            one_way: Vec::new(),
            slopes: Vec::new(),
        };
        if !attr_bool(entity, "has_collision", true) {
            return shapes;
        }
        let is_sensor = attr_bool(entity, "is_sensor", false);
        for ((column, row), tile) in tilemap.tiles() {
            let cell = IVector::new(column, row);
            match tilemap.tile_collision(tile) {
                TileCollision::Solid => shapes.solid.push(cell),
                TileCollision::OneWay if is_sensor => shapes.solid.push(cell),
                TileCollision::OneWay => shapes.one_way.push(cell),
                TileCollision::Passable => {}
                slope => shapes.slopes.push(((column, row), slope)),
            }
        }
        shapes
    }

    /// How many tiles the solid shape is made of: solid ones and slopes.
    fn solid_count(&self) -> usize {
        self.solid.len() + self.slopes.len()
    }

    /// The shape of the solid tiles and the slopes, `None` without any,
    /// and the parts of a compound one. Without slopes, voxels, which a
    /// change of tiles edits in place. With slopes, a compound of the
    /// squares and the slopes' polygons, made again whole by a change (a
    /// voxel can only be a square): its parts don't catch bodies sliding
    /// across the edges between them either, as those are inside it
    /// (`CompoundFlags::FIX_INTERNAL_EDGES`). Even the squares are convex
    /// polygons: parry leaves the edges of cuboids that touch cuboids as
    /// they are.
    fn solid_shape(&self) -> (Option<SharedShape>, Vec<TilePart>) {
        if self.slopes.is_empty() {
            let shape =
                (!self.solid.is_empty()).then(|| SharedShape::voxels(self.tile, &self.solid));
            return (shape, Vec::new());
        }
        // The compound's parts: each a polygon's corners, in tiles from the
        // map's origin
        let squares: HashSet<(i32, i32)> = self.solid.iter().map(|cell| (cell.x, cell.y)).collect();
        let mut merged = HashSet::new();
        let mut polygons: Vec<Vec<(f32, f32)>> = Vec::new();
        for &((column, row), kind) in &self.slopes {
            let at = |dx: i32, &(x, y): &(f32, f32)| ((column + dx) as f32 + x, row as f32 + y);
            let mut corners: Vec<(f32, f32)> = kind.shape().iter().map(|p| at(0, p)).collect();
            // A slope and the square on its high side, a hilltop, are one
            // part: as two, the side they'd share would be inside the shape,
            // yet open at its top, where the slope ends, and contacts there
            // would push what passes over that corner as the faces around
            // it do
            let high = match kind {
                TileCollision::SlopeUpRight | TileCollision::GentleUpRightHigh => 1,
                TileCollision::SlopeUpLeft | TileCollision::GentleUpLeftHigh => -1,
                _ => 0,
            };
            if high != 0
                && squares.contains(&(column + high, row))
                && merged.insert((column + high, row))
            {
                corners.extend(TileCollision::Solid.shape().iter().map(|p| at(high, p)));
            }
            polygons.push(corners);
        }
        for cell in &self.solid {
            if !merged.contains(&(cell.x, cell.y)) {
                let corners = TileCollision::Solid.shape();
                polygons.push(
                    corners
                        .iter()
                        .map(|&(x, y)| (cell.x as f32 + x, cell.y as f32 + y))
                        .collect(),
                );
            }
        }
        let shapes: Vec<(Pose, SharedShape)> = polygons
            .iter()
            .filter_map(|corners| {
                let points: Vec<Vector> = corners
                    .iter()
                    .map(|&(x, y)| Vector::new(x * self.tile.x, y * self.tile.y))
                    .collect();
                // (Only where the numbers are too big to tell the corners
                // apart does a polygon fail)
                Some((Pose::IDENTITY, SharedShape::convex_hull(&points)?))
            })
            .collect();
        if shapes.is_empty() {
            return (None, Vec::new());
        }
        let compound = Compound::with_flags(shapes, CompoundFlags::FIX_INTERNAL_EDGES, None);
        // One part per tile, for outlines
        let parts = self
            .solid
            .iter()
            .map(|cell| ((cell.x, cell.y), TileCollision::Solid))
            .chain(self.slopes.iter().copied())
            .collect();
        (Some(SharedShape::new(compound)), parts)
    }
}

/// Whether a collider is a one-way platform (a tilemap's one-way tiles).
fn is_one_way(colliders: &ColliderSet, handle: ColliderHandle) -> bool {
    colliders.get(handle).is_some_and(is_one_way_collider)
}

/// Whether this collider is a one-way platform (see [`is_one_way`]).
fn is_one_way_collider(collider: &Collider) -> bool {
    collider
        .active_hooks()
        .contains(ActiveHooks::MODIFY_SOLVER_CONTACTS)
}

/// Physics hooks making colliders with
/// [`ActiveHooks::MODIFY_SOLVER_CONTACTS`] (a tilemap's one-way tiles) solid
/// only for bodies coming from above: a body jumps up through them, lands on
/// them, and walks through them sideways. Bodies in `dropping` fall through
/// them (see [`PhysicsEngine::drop_through_platforms`]).
struct OneWayPlatforms<'a> {
    dropping: &'a HashSet<RigidBodyHandle>,
}

impl PhysicsHooks for OneWayPlatforms<'_> {
    fn modify_solver_contacts(&self, context: &mut ContactModificationContext) {
        let colliders = context.colliders;
        // Contact normals point out of collider1: the allowed one points up
        // (-y) out of a platform, or down into it
        let (allowed, other_body) = if is_one_way(colliders, context.collider1) {
            (Vector::new(0.0, -1.0), context.rigid_body2)
        } else if is_one_way(colliders, context.collider2) {
            (Vector::new(0.0, 1.0), context.rigid_body1)
        } else {
            return;
        };
        if other_body.is_some_and(|body| self.dropping.contains(&body)) {
            if let Some(rigid) = context.rigid_mut() {
                rigid.solver_contacts.clear();
                *rigid.user_data = ONE_WAY_REFUSED;
            }
            return;
        }
        let Some(collider1) = colliders.get(context.collider1) else {
            return;
        };
        // ...in collider1's frame, which a rotating body turns
        let allowed = collider1.rotation().inverse() * allowed;
        context.update_as_oneway_platform(allowed, ONE_WAY_ALLOWED_ANGLE);
    }
}

/// What moves bodies by animating their entities' `x` and `y` (see
/// [`PhysicsEngine::drive`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Driver {
    /// Keyframe clips
    Clips,
    /// Scripts' tweens
    Tweens,
}

/// The kinematic bodies a driver set moving, and along which axes: in its
/// last round, and so far in this one.
#[derive(Default)]
struct DriveRounds {
    last: HashMap<Uuid, [bool; 2]>,
    now: HashMap<Uuid, [bool; 2]>,
}

pub struct PhysicsEngine {
    world: PhysicsWorld,
    bodies: HashMap<Uuid, BodyInfo>,
    /// The entities whose bodies are carried (see `BodyInfo::carried`), so
    /// each step visits only them
    carried: HashSet<Uuid>,
    time_step: f32,
    /// Real duration of the current rendered frame (see `begin_frame`).
    frame_dt: f32,
    /// Linear and angular impulses from `apply_force` / `apply_torque`,
    /// applied at the next simulation step.
    pending_impulses: HashMap<Uuid, (Vector, f32)>,
    /// Bodies falling through one-way platforms, until they're clear of them
    dropping: HashSet<RigidBodyHandle>,
    /// Invalid attribute values already reported, so entities added again
    /// and again (spawned copies) don't flood the console.
    reported_problems: HashSet<String>,
    /// Joints, by id (see `joints.rs`)
    joints: HashMap<u64, joints::JointRecord>,
    /// The joint each entity's `joint` attributes made
    attribute_joints: HashMap<Uuid, u64>,
    /// The last joint id given
    next_joint: u64,
    /// A fixed body without colliders at the world's origin, which joints
    /// hold bodies to the world with
    world_anchor: Option<RigidBodyHandle>,
    /// The kinematic bodies clips and tweens move (see `drive`)
    driven: HashMap<Driver, DriveRounds>,
    /// The entities whose bodies are characters, so each step visits only
    /// them (see `character.rs`)
    characters: HashSet<Uuid>,
}

impl Default for PhysicsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsEngine {
    pub fn new() -> Self {
        Self {
            world: new_world(
                Vector::new(DEFAULT_GRAVITY.0, DEFAULT_GRAVITY.1),
                DEFAULT_TIME_STEP,
            ),
            bodies: HashMap::new(),
            carried: HashSet::new(),
            time_step: DEFAULT_TIME_STEP,
            frame_dt: DEFAULT_TIME_STEP,
            pending_impulses: HashMap::new(),
            dropping: HashSet::new(),
            reported_problems: HashSet::new(),
            joints: HashMap::new(),
            attribute_joints: HashMap::new(),
            next_joint: 0,
            world_anchor: None,
            driven: HashMap::new(),
            characters: HashSet::new(),
        }
    }

    /// Set the global gravity vector (screen space: +y is down).
    pub fn set_gravity(&mut self, x: f32, y: f32) {
        self.world.gravity = Vector::new(x, y);
    }

    /// Current global gravity vector.
    pub fn get_gravity(&self) -> (f32, f32) {
        (self.world.gravity.x, self.world.gravity.y)
    }

    /// Set the fixed simulation step, in seconds. Non-positive or
    /// non-finite values are ignored.
    pub fn set_time_step(&mut self, time_step: f32) {
        if time_step > 0.0 && time_step.is_finite() {
            self.time_step = time_step;
            self.world.integration_parameters.dt = time_step;
        }
    }

    pub fn get_time_step(&self) -> f32 {
        self.time_step
    }

    /// Mirror an entity into the physics world, replacing its previous body
    /// if it already has one, as a top-level entity: its `x`/`y` are where
    /// it is in the world. [`add_scene_entity`](Self::add_scene_entity)
    /// places a child where its parents take it.
    ///
    /// Entities take part only if they have at least one of the
    /// `has_gravity`, `has_collision` or `creates_gravity` attributes.
    pub fn add_entity(&mut self, entity: &Entity) {
        self.add_placed(
            entity,
            Placement {
                world: WorldTransform::local(entity),
                carried: false,
                enabled: entity.active,
            },
        );
    }

    /// Mirror an entity of `scene` into the physics world (see
    /// [`add_entity`](Self::add_entity)), where the scene puts it: a child
    /// where its parents take it. A fixed or kinematic child is carried by
    /// its parent; a dynamic one moves on its own, in the world. Its body
    /// is enabled when the entity is active, its parents too. The entity
    /// needn't be in the scene yet (a copy about to be added); its parent
    /// must.
    pub fn add_scene_entity(&mut self, scene: &Scene, entity: &Entity) {
        self.add_placed(
            entity,
            Placement {
                world: scene.world_transform_of(entity),
                carried: is_carried(scene, entity),
                enabled: scene.is_active(entity),
            },
        );
    }

    /// Bring the bodies of `ids` up to date after their entities changed
    /// parents or were activated or set aside (an entity and everything
    /// under it): each is enabled while its entity is active, its parents
    /// too, and made again, where it is and keeping its velocity, when it
    /// starts or stops being carried (a fixed entity put under another).
    pub fn refresh_bodies(&mut self, scene: &Scene, ids: &[Uuid]) {
        let mut made_again = false;
        for id in ids {
            let (Some(entity), Some(info)) = (scene.entities.get(id), self.bodies.get(id)) else {
                continue;
            };
            if is_carried(scene, entity) == info.carried {
                self.set_enabled(*id, scene.is_active(entity));
                continue;
            }
            let velocity = self.get_velocity(*id);
            let spin = self.get_angular_velocity(*id);
            self.add_scene_entity(scene, entity);
            made_again = true;
            if let Some(velocity) = velocity {
                self.set_velocity(*id, velocity);
            }
            if let Some(spin) = spin {
                self.set_angular_velocity(*id, spin);
            }
        }
        // A body made again lost its joints: those its attributes and the
        // others' make come back
        if made_again {
            let all: Vec<Uuid> = scene.entities.keys().copied().collect();
            self.connect_joints(scene, &all);
        }
    }

    fn add_placed(&mut self, entity: &Entity, placement: Placement) {
        let participates = ["has_gravity", "has_collision", "creates_gravity"]
            .iter()
            .any(|name| entity.attribute(name).is_some());
        if !participates {
            return;
        }
        if self.bodies.contains_key(&entity.id) {
            self.remove_entity(entity.id);
        }
        if let Some(tilemap) = &entity.tilemap {
            self.add_tilemap(entity, tilemap, placement);
            return;
        }

        let is_movable = attr_bool(entity, "is_movable", false);
        let has_gravity = attr_bool(entity, "has_gravity", false);
        let has_collision = attr_bool(entity, "has_collision", true);
        let can_rotate = attr_bool(entity, "can_rotate", false);
        let is_kinematic = attr_bool(entity, "is_kinematic", false);
        let is_character = attr_bool(entity, "is_character", false);
        let gravity_scale = attr_float(entity, "gravity_scale", 1.0);
        let world = placement.world;
        let rotation = world.rotation.to_radians();

        let size = entity_size(entity);
        let half_extents = size.map_or((0.0, 0.0), |(w, h)| (w / 2.0, h / 2.0));
        let origin = Vector::new(world.x + half_extents.0, world.y + half_extents.1);

        // - carried: a fixed or kinematic child, placed where its parents
        //   take it before each step (see carry_bodies)
        // - character: moved before each step by its velocity and gravity,
        //   through what's in its way (see character.rs)
        // - kinematic: moved only via set_velocity; ignores gravity, forces
        //   and pushes from dynamic bodies (script-driven obstacles)
        // - dynamic (is_movable): full simulation
        // - fixed: static geometry
        let builder = if placement.carried || is_character {
            RigidBodyBuilder::kinematic_position_based()
        } else if is_kinematic {
            // A sleeping kinematic body would freeze mid-motion: a constant
            // velocity doesn't wake it up
            RigidBodyBuilder::kinematic_velocity_based().can_sleep(false)
        } else if is_movable {
            let mut builder = RigidBodyBuilder::dynamic().gravity_scale(if has_gravity {
                gravity_scale
            } else {
                0.0
            });
            if !can_rotate {
                builder = builder.lock_rotations();
            }
            if !has_collision {
                // Mass normally comes from the collider; without one, gravity
                // and forces would have nothing to act on
                builder = builder.additional_mass(1.0);
            }
            builder
        } else {
            RigidBodyBuilder::fixed()
        };
        // An inactive entity's body is there, disabled, for when it's
        // activated (see set_enabled)
        let body = self.world.insert_body(
            builder
                .translation(origin)
                .rotation(rotation)
                .enabled(placement.enabled)
                .user_data(entity.id.as_u128())
                .build(),
        );

        let collider = has_collision
            .then(|| self.insert_collider(entity, collider_builder(entity, size), body));
        let character = is_character.then(|| {
            let scale = if has_gravity { gravity_scale } else { 0.0 };
            let mut character =
                character::Character::new(entity, scale, size.map_or(0.0, |(_, h)| h));
            if let Some(collider) = collider.and_then(|handle| self.world.colliders.get(handle))
                && collider.mass() > 0.0
            {
                character.mass = collider.mass();
            }
            self.characters.insert(entity.id);
            character
        });

        if placement.carried {
            self.carried.insert(entity.id);
        }
        self.bodies.insert(
            entity.id,
            BodyInfo {
                body,
                collider,
                one_way_collider: None,
                voxel_counts: [0, 0],
                tile_parts: Vec::new(),
                tile_size: (0.0, 0.0),
                half_extents,
                is_fixed: !is_kinematic && !is_movable && !is_character,
                carried: placement.carried,
                kinematic: is_kinematic && !is_character,
                carried_motion: (Vector::ZERO, 0.0),
                writes_rotation: is_movable
                    && !is_kinematic
                    && !is_character
                    && can_rotate
                    && !placement.carried,
                affected_by_gravity: has_gravity && !is_character,
                position_attr: entity.attribute("position").map(|a| a.id),
                character,
            },
        );
    }

    /// Remove an entity's body and collider. Does nothing if it has none.
    pub fn remove_entity(&mut self, entity_id: Uuid) {
        self.pending_impulses.remove(&entity_id);
        self.carried.remove(&entity_id);
        self.characters.remove(&entity_id);
        if let Some(info) = self.bodies.remove(&entity_id) {
            self.dropping.remove(&info.body);
            // Also removes the attached collider and joints
            self.world.remove_body(info.body);
            self.forget_joints(entity_id);
        }
    }

    /// Let an entity's body fall through the one-way platforms it stands
    /// on, or touches: they stop holding it until it's clear of all of
    /// them, and hold it as usual again after. A body touching none is left
    /// as it is. Returns whether it falls through any: `false` on solid
    /// ground, or for an entity without a body.
    pub fn drop_through_platforms(&mut self, entity_id: Uuid) -> bool {
        let Some(info) = self.bodies.get(&entity_id) else {
            return false;
        };
        let body = info.body;
        if !self.touches_one_way_platform(body) {
            return false;
        }
        self.dropping.insert(body);
        // Resting bodies sleep
        self.world.wake_up(body, true);
        true
    }

    /// Stop the drops of the bodies clear of every one-way platform.
    fn end_finished_drops(&mut self) {
        let finished: Vec<RigidBodyHandle> = self
            .dropping
            .iter()
            .filter(|body| !self.touches_one_way_platform(**body))
            .copied()
            .collect();
        for body in finished {
            self.dropping.remove(&body);
        }
    }

    /// Whether a body has contact points with a one-way platform, even ones
    /// the platform refuses.
    fn touches_one_way_platform(&self, body: RigidBodyHandle) -> bool {
        let Some(rigid_body) = self.world.bodies.get(body) else {
            return false;
        };
        rigid_body.colliders().iter().any(|&collider| {
            self.world
                .narrow_phase
                .contact_pairs_with(collider)
                .any(|pair| {
                    let other = if pair.collider1 == collider {
                        pair.collider2
                    } else {
                        pair.collider1
                    };
                    is_one_way(&self.world.colliders, other)
                        && pair
                            .manifolds()
                            .iter()
                            .any(|manifold| !manifold.points.is_empty())
                })
        })
    }

    /// Mirror every qualifying entity of the scene into the physics world
    /// (see [`add_scene_entity`](Self::add_scene_entity)), then join the
    /// bodies their `joint` attributes join (see
    /// [`connect_joints`](Self::connect_joints)).
    pub fn load_scene(&mut self, scene: &Scene) {
        for entity in scene.entities.values() {
            self.add_scene_entity(scene, entity);
        }
        let ids: Vec<Uuid> = scene.entities.keys().copied().collect();
        self.connect_joints(scene, &ids);
    }

    /// Start a rendered frame lasting `frame_dt` seconds. Forces applied
    /// during the frame are integrated over this duration, which keeps
    /// their effect independent of the display refresh rate.
    pub fn begin_frame(&mut self, frame_dt: f32) {
        if frame_dt > 0.0 && frame_dt.is_finite() {
            self.frame_dt = frame_dt;
        }
    }

    /// Advance the simulation by one fixed step and write the resulting
    /// positions (and rotations of rotating bodies) back into the scene.
    /// Carried bodies (fixed and kinematic children) first go where their
    /// parents take them.
    pub fn step(&mut self, scene: &mut Scene) {
        // Bodies whose entity is gone (e.g. removed by a script) must not
        // keep colliding as invisible obstacles
        let orphaned: Vec<Uuid> = self
            .bodies
            .keys()
            .filter(|id| !scene.entities.contains_key(*id))
            .copied()
            .collect();
        for id in orphaned {
            self.remove_entity(id);
        }

        for (id, (linear, angular)) in std::mem::take(&mut self.pending_impulses) {
            if let Some(character) = self
                .bodies
                .get_mut(&id)
                .and_then(|info| info.character.as_mut())
            {
                character.velocity += linear / character.mass;
                continue;
            }
            if let Some(rb) = self.body_mut(id) {
                rb.apply_impulse(linear, true);
                rb.apply_torque_impulse(angular, true);
            }
        }

        self.carry_bodies(scene);
        // Characters move through the world where carried bodies are going
        self.move_characters();
        self.apply_gravity_fields(scene);
        let hooks = OneWayPlatforms {
            dropping: &self.dropping,
        };
        self.world.step_with_events(&hooks, &());
        self.end_finished_drops();

        // Field forces are persistent in rapier; they're recomputed each step
        for (_, rb) in self.world.bodies.iter_mut() {
            rb.reset_forces(false);
            rb.reset_torques(false);
        }

        self.write_back(scene);
    }

    /// Before a step: kinematic children move by their own velocity
    /// relative to their parents (their `x`/`y` and `rotation` change), then
    /// every carried body is given the place its parents take it to, which
    /// it reaches during the step. A tilemap doesn't turn.
    fn carry_bodies(&mut self, scene: &mut Scene) {
        if self.carried.is_empty() {
            return;
        }
        let dt = self.time_step;
        for id in &self.carried {
            let Some(info) = self.bodies.get(id) else {
                continue;
            };
            let (linear, angular) = info.carried_motion;
            if linear == Vector::ZERO && angular == 0.0 {
                continue;
            }
            if let Some(entity) = scene.entities.get_mut(id) {
                let _ = entity.set_x(entity.get_x() + linear.x * dt);
                let _ = entity.set_y(entity.get_y() + linear.y * dt);
                if angular != 0.0 {
                    let rotation = entity.get_float("rotation").unwrap_or(0.0);
                    set_float_attribute(entity, "rotation", rotation + angular.to_degrees() * dt);
                }
            }
        }
        for id in &self.carried {
            let (Some(info), Some(entity)) = (self.bodies.get(id), scene.entities.get(id)) else {
                continue;
            };
            let Some(rb) = self.world.bodies.get_mut(info.body) else {
                continue;
            };
            let world = scene.world_transform_of(entity);
            let center = Vector::new(world.x + info.half_extents.0, world.y + info.half_extents.1);
            let angle = if entity.tilemap.is_some() {
                0.0
            } else {
                world.rotation.to_radians()
            };
            if center.is_finite() && angle.is_finite() {
                rb.set_next_kinematic_position(Pose::new(center, angle));
            }
        }
    }

    /// After a step: where moving bodies went, written back into the scene.
    /// A top-level entity's `x`/`y` (and `rotation`, for a body that turns)
    /// are where its body is; a dynamic child's are relative to its parent,
    /// worked out after its parent's, which may have moved too. Carried
    /// bodies are where the scene put them.
    fn write_back(&self, scene: &mut Scene) {
        let mut children = Vec::new();
        for (id, info) in &self.bodies {
            if info.is_fixed || info.carried {
                continue;
            }
            // One lookup per body: this runs for every moving body, every step
            let (Some(rb), Some(entity)) =
                (self.world.bodies.get(info.body), scene.entities.get_mut(id))
            else {
                continue;
            };
            let origin = rb.translation();
            let (x, y) = (
                origin.x - info.half_extents.0,
                origin.y - info.half_extents.1,
            );
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            let rotation = info
                .writes_rotation
                .then(|| rb.rotation().angle().to_degrees())
                .filter(|degrees| degrees.is_finite());
            if entity.parent.is_some() {
                children.push((*id, x, y, rotation));
            } else {
                write_pose(entity, (x, y), rotation, info.position_attr);
            }
        }
        if children.is_empty() {
            return;
        }
        // Parents first; a parent that isn't in the scene makes a
        // top-level entity
        children.sort_by_cached_key(|(id, ..)| {
            scene
                .entities
                .get(id)
                .map_or(0, |entity| scene.depth(entity))
        });
        for (id, x, y, rotation) in children {
            let Some(entity) = scene.entities.get(&id) else {
                continue;
            };
            let now = scene.world_transform_of(entity);
            let world = WorldTransform {
                x,
                y,
                rotation: rotation.unwrap_or(now.rotation),
                ..now
            };
            let local = scene.local_transform_for(entity, world);
            let position_attr = self.bodies.get(&id).and_then(|info| info.position_attr);
            if let Some(entity) = scene.entities.get_mut(&id) {
                let rotation = rotation.map(|_| local.rotation);
                write_pose(entity, (local.x, local.y), rotation, position_attr);
            }
        }
    }

    /// Remove every body and collider and restore the default gravity.
    /// The time step is kept.
    pub fn cleanup(&mut self) {
        self.bodies.clear();
        self.carried.clear();
        self.characters.clear();
        self.pending_impulses.clear();
        self.dropping.clear();
        self.reported_problems.clear();
        self.joints.clear();
        self.attribute_joints.clear();
        self.world_anchor = None;
        self.driven.clear();
        self.world = new_world(
            Vector::new(DEFAULT_GRAVITY.0, DEFAULT_GRAVITY.1),
            self.time_step,
        );
    }

    /// A body's velocity; a kinematic child's relative to its parent; a
    /// character's, which it moves at (see `character.rs`).
    pub fn get_velocity(&self, entity_id: Uuid) -> Option<(f32, f32)> {
        if let Some(info) = self.bodies.get(&entity_id) {
            if let Some(character) = &info.character {
                return Some((character.velocity.x, character.velocity.y));
            }
            if info.carried {
                let v = info.carried_motion.0;
                return Some((v.x, v.y));
            }
        }
        self.body(entity_id).map(|rb| {
            let v = rb.linvel();
            (v.x, v.y)
        })
    }

    /// Set a body's velocity. A kinematic child moves at it relative to its
    /// parent (along with it); a fixed one doesn't move by itself; a
    /// character moves at it through the world (see `character.rs`).
    pub fn set_velocity(&mut self, entity_id: Uuid, velocity: (f32, f32)) {
        if let Some(character) = self
            .bodies
            .get_mut(&entity_id)
            .and_then(|info| info.character.as_mut())
        {
            let velocity = Vector::new(velocity.0, velocity.1);
            if velocity.is_finite() {
                character.velocity = velocity;
            }
            return;
        }
        if let Some(info) = self.bodies.get_mut(&entity_id)
            && info.carried
        {
            if info.kinematic {
                info.carried_motion.0 = Vector::new(velocity.0, velocity.1);
            }
            return;
        }
        if let Some(rb) = self.body_mut(entity_id) {
            rb.set_linvel(Vector::new(velocity.0, velocity.1), true);
        }
    }

    /// Push the body with a force for the duration of the current frame
    /// (see [`begin_frame`](Self::begin_frame)). Call it every frame for a
    /// continuous force.
    pub fn apply_force(&mut self, entity_id: Uuid, force: (f32, f32)) {
        if self.bodies.contains_key(&entity_id) {
            let impulse = Vector::new(force.0, force.1) * self.frame_dt;
            self.pending_impulses.entry(entity_id).or_default().0 += impulse;
        }
    }

    /// Apply an instantaneous change in momentum: a character's velocity
    /// changes by the impulse over its mass.
    pub fn apply_impulse(&mut self, entity_id: Uuid, impulse: (f32, f32)) {
        if let Some(character) = self
            .bodies
            .get_mut(&entity_id)
            .and_then(|info| info.character.as_mut())
        {
            let change = Vector::new(impulse.0, impulse.1) / character.mass;
            if change.is_finite() {
                character.velocity += change;
            }
            return;
        }
        if let Some(rb) = self.body_mut(entity_id) {
            rb.apply_impulse(Vector::new(impulse.0, impulse.1), true);
        }
    }

    /// Teleport a body so the entity's top-left corner is at `(x, y)` in the
    /// world. Velocity is kept; a character touches nothing until its next
    /// step.
    pub fn set_position(&mut self, entity_id: Uuid, x: f32, y: f32) {
        let Some(info) = self.bodies.get_mut(&entity_id) else {
            return;
        };
        if let Some(character) = &mut info.character {
            character.state = CharacterState::default();
        }
        let origin = Vector::new(x + info.half_extents.0, y + info.half_extents.1);
        if let Some(rb) = self.world.bodies.get_mut(info.body) {
            rb.set_translation(origin, true);
        }
    }

    /// Move an entity's body where something animating the entity put it
    /// (`x`, `y`: its top-left corner in the world), as clips and tweens do.
    /// A kinematic body is teleported there and moves on at `velocity`
    /// (units per second along x and y; `None` leaves an axis's as it is),
    /// the speed it's being moved at, until the driver moves it again or
    /// stops moving it (see [`end_drive`](Self::end_drive)): what rests on
    /// it is carried along, and [`get_velocity`](Self::get_velocity) says
    /// how fast it goes. A carried body (a fixed or kinematic child) goes
    /// there during the next step, as it follows the scene. Other bodies
    /// are teleported, as by [`set_position`](Self::set_position).
    pub fn drive(
        &mut self,
        driver: Driver,
        entity_id: Uuid,
        (x, y): (f32, f32),
        velocity: [Option<f32>; 2],
    ) {
        let Some(info) = self.bodies.get(&entity_id) else {
            return;
        };
        if info.carried {
            return;
        }
        let kinematic = info.kinematic;
        self.set_position(entity_id, x, y);
        let velocity = velocity.map(|v| v.filter(|v| v.is_finite()));
        if !kinematic || velocity == [None, None] {
            return;
        }
        if let Some(rb) = self.body_mut(entity_id) {
            let mut linvel = rb.linvel();
            if let Some(vx) = velocity[0] {
                linvel.x = vx;
            }
            if let Some(vy) = velocity[1] {
                linvel.y = vy;
            }
            rb.set_linvel(linvel, true);
        }
        let axes = self
            .driven
            .entry(driver)
            .or_default()
            .now
            .entry(entity_id)
            .or_default();
        axes[0] |= velocity[0].is_some();
        axes[1] |= velocity[1].is_some();
    }

    /// End a driver's round (a frame of clips, or of tweens): the
    /// kinematic bodies it set moving in its last round but not in this one
    /// stop, along the axes it moved them.
    pub fn end_drive(&mut self, driver: Driver) {
        let Some(rounds) = self.driven.get_mut(&driver) else {
            return;
        };
        let now = std::mem::take(&mut rounds.now);
        let last = std::mem::replace(&mut rounds.last, now);
        let stopped: Vec<(Uuid, [bool; 2])> = last
            .into_iter()
            .filter_map(|(id, axes)| {
                let still = rounds.last.get(&id).copied().unwrap_or_default();
                let stop = [axes[0] && !still[0], axes[1] && !still[1]];
                (stop != [false, false]).then_some((id, stop))
            })
            .collect();
        for (id, stop) in stopped {
            if let Some(rb) = self.body_mut(id) {
                let mut linvel = rb.linvel();
                if stop[0] {
                    linvel.x = 0.0;
                }
                if stop[1] {
                    linvel.y = 0.0;
                }
                rb.set_linvel(linvel, true);
            }
        }
    }

    /// Enable or disable an entity's body, as the entity becomes active or
    /// inactive: a disabled body neither moves nor collides, as if it were
    /// gone, and is found by no query. Does nothing without a body.
    pub fn set_enabled(&mut self, entity_id: Uuid, enabled: bool) {
        let Some(info) = self.bodies.get(&entity_id) else {
            return;
        };
        if let Some(body) = self.world.bodies.get_mut(info.body) {
            body.set_enabled(enabled);
        }
    }

    /// Whether an entity has a body that's enabled (see
    /// [`set_enabled`](Self::set_enabled)).
    pub fn is_enabled(&self, entity_id: Uuid) -> bool {
        self.bodies
            .get(&entity_id)
            .and_then(|info| self.world.bodies.get(info.body))
            .is_some_and(|body| body.is_enabled())
    }

    /// Where the entity's body is: the middle of its collider (a tilemap's
    /// top-left corner); `None` without a body.
    pub fn body_center(&self, entity_id: Uuid) -> Option<(f32, f32)> {
        let info = self.bodies.get(&entity_id)?;
        let translation = self.world.bodies.get(info.body)?.translation();
        Some((translation.x, translation.y))
    }

    /// A body's angular velocity, in radians a second.
    pub fn get_angular_velocity(&self, entity_id: Uuid) -> Option<f32> {
        if let Some(info) = self.bodies.get(&entity_id)
            && info.carried
        {
            return Some(info.carried_motion.1);
        }
        self.body(entity_id).map(|rb| rb.angvel())
    }

    /// Set a body's angular velocity, in radians a second; a kinematic
    /// child turns at it relative to its parent.
    pub fn set_angular_velocity(&mut self, entity_id: Uuid, angular_velocity: f32) {
        if let Some(info) = self.bodies.get_mut(&entity_id)
            && info.carried
        {
            if info.kinematic {
                info.carried_motion.1 = angular_velocity;
            }
            return;
        }
        if let Some(rb) = self.body_mut(entity_id) {
            rb.set_angvel(angular_velocity, true);
        }
    }

    /// How strongly gravity pulls the entity's body, while it plays: 1 as
    /// usual, 0 not at all, 2 twice as much (its `gravity_scale` attribute
    /// stays as it is). Returns whether the entity has a body; only a
    /// dynamic one falls.
    pub fn set_gravity_scale(&mut self, entity_id: Uuid, scale: f32) -> bool {
        let Some(info) = self.bodies.get_mut(&entity_id) else {
            return false;
        };
        if let Some(character) = &mut info.character {
            if scale.is_finite() {
                character.gravity_scale = scale;
            }
            return true;
        }
        let body = info.body;
        if let Some(rb) = self.world.bodies.get_mut(body) {
            rb.set_gravity_scale(scale, false);
        }
        // A body at rest is asleep: woken, it falls
        self.world.wake_up(body, true);
        true
    }

    /// Spin the body with a torque for the duration of the current frame,
    /// like [`apply_force`](Self::apply_force).
    pub fn apply_torque(&mut self, entity_id: Uuid, torque: f32) {
        if self.bodies.contains_key(&entity_id) {
            self.pending_impulses.entry(entity_id).or_default().1 += torque * self.frame_dt;
        }
    }

    /// A tilemap's body: fixed (or carried, under a parent) with its origin
    /// where the entity is (the top-left corner of cell (0, 0)), unturned,
    /// and with `has_collision` colliding
    /// where the map has tiles, as each tile's [`TileCollision`] says. The
    /// solid cells and the slopes form one collider (see [`TileShapes`]),
    /// which keeps bodies sliding along a row of tiles from catching on the
    /// edges between them; the one-way cells form another, which
    /// [`OneWayPlatforms`] makes solid only from above.
    fn add_tilemap(&mut self, entity: &Entity, tilemap: &Tilemap, placement: Placement) {
        let origin = Vector::new(placement.world.x, placement.world.y);
        let builder = if placement.carried {
            RigidBodyBuilder::kinematic_position_based()
        } else {
            RigidBodyBuilder::fixed()
        };
        let body = self.world.insert_body(
            builder
                .translation(origin)
                .enabled(placement.enabled)
                .user_data(entity.id.as_u128())
                .build(),
        );
        let shapes = TileShapes::of(entity, tilemap);
        let tile = shapes.tile;
        let solid_count = shapes.solid_count();
        let (solid, tile_parts) = shapes.solid_shape();
        let collider =
            solid.map(|shape| self.insert_collider(entity, ColliderBuilder::new(shape), body));
        let one_way = shapes.one_way;
        let one_way_collider = (!one_way.is_empty()).then(|| {
            let builder = ColliderBuilder::voxels(tile, &one_way)
                .active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS);
            self.insert_collider(entity, builder, body)
        });
        // The body is fixed, so its mass doesn't matter, and working it out
        // goes through every tile: rapier would after every change of tiles
        for handle in collider.into_iter().chain(one_way_collider) {
            if let Some(collider) = self.world.colliders.get_mut(handle) {
                collider.set_density(0.0);
            }
        }
        if placement.carried {
            self.carried.insert(entity.id);
        }
        self.bodies.insert(
            entity.id,
            BodyInfo {
                body,
                collider,
                one_way_collider,
                voxel_counts: [solid_count, one_way.len()],
                tile_parts,
                tile_size: (tile.x, tile.y),
                half_extents: (0.0, 0.0),
                is_fixed: true,
                carried: placement.carried,
                kinematic: false,
                carried_motion: (Vector::ZERO, 0.0),
                writes_rotation: false,
                affected_by_gravity: false,
                position_attr: None,
                character: None,
            },
        );
    }

    /// Attach a collider shaped by `builder` to `body`, with the entity's
    /// material (`density`, `friction`, `restitution`), `is_sensor` and
    /// collision layers.
    fn insert_collider(
        &mut self,
        entity: &Entity,
        builder: ColliderBuilder,
        body: RigidBodyHandle,
    ) -> ColliderHandle {
        let is_sensor = attr_bool(entity, "is_sensor", false);
        let (groups, problems) = collision_groups(entity);
        for problem in problems {
            if self.reported_problems.insert(problem.clone()) {
                LOGGER.warning(problem);
            }
        }
        let mut builder = builder
            .density(attr_float(entity, "density", 1.0))
            .friction(attr_float(entity, "friction", 0.5))
            .restitution(attr_float(entity, "restitution", 0.0))
            .sensor(is_sensor)
            .collision_groups(groups)
            .user_data(entity.id.as_u128());
        if is_sensor || attr_bool(entity, "is_character", false) {
            // Trigger zones notice every kind of body, including kinematic
            // ones entering fixed zones; characters touch fixed bodies too
            // (on_collision, get_colliding_entities, dropping through
            // one-way platforms)
            builder = builder.active_collision_types(ActiveCollisionTypes::all());
        }
        self.world.insert_collider(builder.build(), Some(body))
    }

    /// Bring a tilemap's colliders up to date after the tiles of `cells`
    /// changed (a script broke a block, filled an area): only those cells'
    /// voxels change, which costs the same on a map of any size, except on
    /// a map with slopes, whose solid tiles are one compound shape, made
    /// again whole. Bodies touching the map around them
    /// wake up, so none stays floating where a tile was removed. When a
    /// kind of tile the map had none of appears (its first one-way tile,
    /// say), the colliders are rebuilt instead (see
    /// [`update_tilemap`](Self::update_tilemap)). Does nothing for an
    /// entity without a body.
    pub fn update_tilemap_cells(&mut self, entity: &Entity, cells: &[(i32, i32)]) {
        let (Some(tilemap), Some(info)) = (&entity.tilemap, self.bodies.get(&entity.id)) else {
            return;
        };
        if cells.is_empty() {
            return;
        }
        let has_collision = attr_bool(entity, "has_collision", true);
        let is_sensor = attr_bool(entity, "is_sensor", false);
        let kind = |(column, row): (i32, i32)| {
            let tile = tilemap.get(column, row).filter(|_| has_collision);
            tile.map(|tile| tilemap.tile_collision(tile))
        };
        // Whether a cell is part of the solid collider, and of the one-way
        // one (see TileShapes)
        let wanted = |cell: (i32, i32)| -> [bool; 2] {
            match kind(cell) {
                Some(TileCollision::OneWay) if !is_sensor => [false, true],
                Some(TileCollision::Passable) | None => [false, false],
                Some(_) => [true, false],
            }
        };
        // The solid tiles of a map with slopes are a compound, made again
        // whole
        let compound = !info.tile_parts.is_empty()
            || cells
                .iter()
                .any(|&cell| kind(cell).is_some_and(TileCollision::is_slope));
        let handles = [info.collider, info.one_way_collider];
        let missing = cells.iter().any(|&cell| {
            let wanted = wanted(cell);
            (wanted[0] && handles[0].is_none()) || (wanted[1] && handles[1].is_none())
        });
        if missing {
            self.update_tilemap(entity);
            return;
        }

        // Bodies touching the map near the cells, found before a collider
        // may go
        let tile = (tilemap.tile_size.0 as f32, tilemap.tile_size.1 as f32);
        let (mut first, mut last) = (cells[0], cells[0]);
        for &(column, row) in cells {
            first = (first.0.min(column), first.1.min(row));
            last = (last.0.max(column), last.1.max(row));
        }
        // The map's origin, where its body is
        let origin = self
            .world
            .bodies
            .get(info.body)
            .map_or((entity.get_x(), entity.get_y()), |rb| {
                (rb.translation().x, rb.translation().y)
            });
        // One tile around the cells
        let area = Aabb::new(
            Vector::new(
                origin.0 + (first.0 as f32 - 1.0) * tile.0,
                origin.1 + (first.1 as f32 - 1.0) * tile.1,
            ),
            Vector::new(
                origin.0 + (last.0 as f32 + 2.0) * tile.0,
                origin.1 + (last.1 as f32 + 2.0) * tile.1,
            ),
        );
        let touching = self.bodies_touching(handles.into_iter().flatten(), &area);

        let mut counts = info.voxel_counts;
        let mut emptied = Vec::new();
        let mut tile_parts = None;
        if compound && let Some(handle) = handles[0] {
            let shapes = TileShapes::of(entity, tilemap);
            counts[0] = shapes.solid_count();
            let (shape, parts) = shapes.solid_shape();
            match (shape, self.world.colliders.get_mut(handle)) {
                (Some(shape), Some(collider)) => collider.set_shape(shape),
                _ => emptied.push(handle),
            }
            tile_parts = Some(parts);
        }
        for (slot, handle) in handles.into_iter().enumerate() {
            let Some(handle) = handle else {
                continue;
            };
            if slot == 0 && compound {
                continue;
            }
            let Some(voxels) = self
                .world
                .colliders
                .get_mut(handle)
                .and_then(|collider| collider.shape_mut().as_voxels_mut())
            else {
                continue;
            };
            for &cell in cells {
                let filled = wanted(cell)[slot];
                let before = voxels.set_voxel(IVector::new(cell.0, cell.1), filled);
                match (before.is_empty(), filled) {
                    (true, true) => counts[slot] += 1,
                    (false, false) => counts[slot] = counts[slot].saturating_sub(1),
                    _ => {}
                }
            }
            if counts[slot] == 0 {
                emptied.push(handle);
            }
        }
        for handle in &emptied {
            self.world.remove_collider(*handle);
        }
        if let Some(info) = self.bodies.get_mut(&entity.id) {
            info.voxel_counts = counts;
            if let Some(parts) = tile_parts {
                info.tile_parts = parts;
            }
            let gone = |handle: Option<ColliderHandle>| handle.filter(|h| !emptied.contains(h));
            info.collider = gone(info.collider);
            info.one_way_collider = gone(info.one_way_collider);
        }
        for body in touching {
            self.world.wake_up(body, true);
        }
    }

    /// The bodies of colliders in contact with `colliders` whose bounding
    /// box meets `area`.
    fn bodies_touching(
        &self,
        colliders: impl Iterator<Item = ColliderHandle>,
        area: &Aabb,
    ) -> Vec<RigidBodyHandle> {
        let world = &self.world;
        colliders
            .flat_map(|collider| {
                world
                    .narrow_phase
                    .contact_pairs_with(collider)
                    .filter_map(move |pair| {
                        let other = if pair.collider1 == collider {
                            pair.collider2
                        } else {
                            pair.collider1
                        };
                        let other = world.colliders.get(other)?;
                        other
                            .compute_aabb()
                            .intersects(area)
                            .then_some(other.parent()?)
                    })
            })
            .collect()
    }

    /// Rebuild a tilemap's colliders, e.g. after its tileset's collision
    /// changed. Bodies that touched it wake up, so none stays floating where
    /// a tile was removed. Does nothing for an entity without a body (one in
    /// a scene that isn't playing, say). After tiles changed,
    /// [`update_tilemap_cells`](Self::update_tilemap_cells) costs less.
    pub fn update_tilemap(&mut self, entity: &Entity) {
        let Some(info) = self.bodies.get(&entity.id) else {
            return;
        };
        // Made again where it is
        let placement = self.world.bodies.get(info.body).map(|rb| Placement {
            world: WorldTransform {
                x: rb.translation().x,
                y: rb.translation().y,
                ..WorldTransform::default()
            },
            carried: info.carried,
            enabled: rb.is_enabled(),
        });
        let world = &self.world;
        let touching: Vec<RigidBodyHandle> = info
            .colliders()
            .flat_map(|collider| {
                world
                    .narrow_phase
                    .contact_pairs_with(collider)
                    .filter_map(move |pair| {
                        let other = if pair.collider1 == collider {
                            pair.collider2
                        } else {
                            pair.collider1
                        };
                        world.colliders.get(other)?.parent()
                    })
            })
            .collect();
        match placement {
            Some(placement) => self.add_placed(entity, placement),
            None => self.add_entity(entity),
        }
        for body in touching {
            self.world.wake_up(body, true);
        }
    }

    /// Entities whose colliders currently touch this entity's collider, or
    /// overlap it when either is a sensor.
    pub fn get_colliding_entities(&self, entity_id: Uuid) -> Vec<Uuid> {
        let Some(info) = self.bodies.get(&entity_id) else {
            return Vec::new();
        };
        info.colliders()
            .flat_map(|collider| self.colliding_with(collider))
            .collect()
    }

    /// Entities whose colliders touch or overlap this collider.
    fn colliding_with(&self, collider: ColliderHandle) -> Vec<Uuid> {
        let contacts = self
            .world
            .narrow_phase
            .contact_pairs_with(collider)
            // Pairs also exist for shapes that are merely close; only
            // report actual touching
            .filter(|pair| pair.has_any_active_contact())
            .filter_map(|pair| {
                let other = if pair.collider1 == collider {
                    pair.collider2
                } else {
                    pair.collider1
                };
                self.world.colliders.get(other)
            });
        // Sensors don't touch: they overlap
        let overlaps = self
            .world
            .intersection_pairs_with(collider)
            .filter(|(.., intersecting)| *intersecting)
            .map(|(handle1, collider1, _, collider2, _)| {
                if handle1 == collider {
                    collider2
                } else {
                    collider1
                }
            });
        contacts
            .chain(overlaps)
            .map(|other| Uuid::from_u128(other.user_data))
            .collect()
    }

    /// The first collider the segment from `from` to `to` hits, ignoring
    /// sensors and, if given, the body of `exclude` (e.g. the entity casting
    /// the ray). Colliders added since the last [`step`](Self::step) aren't
    /// found yet.
    pub fn raycast(
        &self,
        from: (f32, f32),
        to: (f32, f32),
        exclude: Option<Uuid>,
    ) -> Option<RayHit> {
        let origin = Vector::new(from.0, from.1);
        let delta = Vector::new(to.0 - from.0, to.1 - from.1);
        let length = delta.length();
        if !(length.is_finite() && length > 0.0) {
            return None;
        }
        let ray = Ray::new(origin, delta / length);
        let mut filter = QueryFilter::default().exclude_sensors();
        if let Some(info) = exclude.and_then(|id| self.bodies.get(&id)) {
            filter = filter.exclude_rigid_body(info.body);
        }
        let (handle, hit) = self
            .world
            .cast_ray_and_get_normal(&ray, length, true, filter)?;
        let collider = self.world.colliders.get(handle)?;
        let distance = hit.time_of_impact;
        let point = ray.point_at(distance);
        // A ray that starts inside a collider hits no surface (a compound
        // shape, a tilemap with slopes, would give its part's normal)
        let normal = if distance > 0.0 {
            (hit.normal.x, hit.normal.y)
        } else {
            (0.0, 0.0)
        };
        Some(RayHit {
            entity_id: Uuid::from_u128(collider.user_data),
            point: (point.x, point.y),
            distance,
            normal,
        })
    }

    /// Entities whose colliders contain a point (see [`QueryOptions`]),
    /// nearest first.
    pub fn query_point(&self, point: (f32, f32), options: QueryOptions) -> Vec<Uuid> {
        let at = Vector::new(point.0, point.1);
        let hits = self.world.intersect_point(at, self.query_filter(&options));
        self.nearest_first(hits, at)
    }

    /// Entities whose colliders overlap a rectangle, given by its top-left
    /// corner and its size (see [`QueryOptions`]), nearest to its middle
    /// first. A size that isn't positive finds nothing.
    pub fn query_rect(
        &self,
        min: (f32, f32),
        size: (f32, f32),
        options: QueryOptions,
    ) -> Vec<Uuid> {
        let valid = |v: f32| v.is_finite() && v > 0.0;
        if !(valid(size.0) && valid(size.1) && min.0.is_finite() && min.1.is_finite()) {
            return Vec::new();
        }
        let center = Vector::new(min.0 + size.0 / 2.0, min.1 + size.1 / 2.0);
        let shape = Cuboid::new(Vector::new(size.0 / 2.0, size.1 / 2.0));
        self.query_shape(center, &shape, options)
    }

    /// Entities whose colliders overlap a circle (see [`QueryOptions`]),
    /// nearest to its center first. A radius that isn't positive finds
    /// nothing.
    pub fn query_circle(
        &self,
        center: (f32, f32),
        radius: f32,
        options: QueryOptions,
    ) -> Vec<Uuid> {
        let valid =
            radius.is_finite() && radius > 0.0 && center.0.is_finite() && center.1.is_finite();
        if !valid {
            return Vec::new();
        }
        let shape = Ball::new(radius);
        self.query_shape(Vector::new(center.0, center.1), &shape, options)
    }

    fn query_shape(&self, center: Vector, shape: &dyn Shape, options: QueryOptions) -> Vec<Uuid> {
        let pose = Pose::translation(center.x, center.y);
        let hits = self
            .world
            .intersect_shape(pose, shape, self.query_filter(&options));
        self.nearest_first(hits, center)
    }

    fn query_filter(&self, options: &QueryOptions) -> QueryFilter<'_> {
        let mut filter = QueryFilter::default();
        if !options.sensors {
            filter = filter.exclude_sensors();
        }
        if let Some(info) = options.exclude.and_then(|id| self.bodies.get(&id)) {
            filter = filter.exclude_rigid_body(info.body);
        }
        filter
    }

    /// The entities of colliders a query hit, each once, by the distance
    /// from `center` to their body's position.
    fn nearest_first<'a>(
        &self,
        hits: impl Iterator<Item = (ColliderHandle, &'a Collider)>,
        center: Vector,
    ) -> Vec<Uuid> {
        let mut found: Vec<(f32, Uuid)> = Vec::new();
        for (_, collider) in hits {
            let id = Uuid::from_u128(collider.user_data);
            if found.iter().any(|(_, seen)| *seen == id) {
                continue;
            }
            let position = collider
                .parent()
                .and_then(|body| self.world.bodies.get(body))
                .map_or(collider.translation(), |body| body.translation());
            found.push(((position - center).length_squared(), id));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|(_, id)| id).collect()
    }

    /// World-space outlines of all colliders, for debug drawing.
    pub fn collider_outlines(&self) -> Vec<ColliderOutline> {
        let mut outlines = Vec::new();
        let enabled = |info: &&BodyInfo| {
            self.world
                .bodies
                .get(info.body)
                .is_some_and(|body| body.is_enabled())
        };
        let colliders = self.bodies.values().filter(enabled).flat_map(|info| {
            info.colliders()
                .filter_map(|handle| self.world.colliders.get(handle))
                .map(move |collider| (info, collider))
        });
        for (info, collider) in colliders {
            let center = collider.translation();
            let rotation = collider.rotation().angle();
            let one_way = collider
                .active_hooks()
                .contains(ActiveHooks::MODIFY_SOLVER_CONTACTS);
            let outline = |center: (f32, f32), size: (f32, f32), shape| ColliderOutline {
                center,
                size,
                rotation,
                shape,
                is_sensor: collider.is_sensor(),
                one_way,
            };
            let shape = collider.shape();
            if let Some(ball) = shape.as_ball() {
                let diameter = ball.radius * 2.0;
                outlines.push(outline(
                    (center.x, center.y),
                    (diameter, diameter),
                    ColliderShape::Circle,
                ));
            } else if let Some(cuboid) = shape.as_cuboid() {
                let extents = cuboid.half_extents * 2.0;
                outlines.push(outline(
                    (center.x, center.y),
                    (extents.x, extents.y),
                    ColliderShape::Rectangle,
                ));
            } else if let Some(rounded) = shape.as_round_cuboid() {
                let extents =
                    (rounded.inner_shape.half_extents + Vector::splat(rounded.border_radius)) * 2.0;
                outlines.push(outline(
                    (center.x, center.y),
                    (extents.x, extents.y),
                    ColliderShape::RoundedRectangle,
                ));
            } else if let Some(voxels) = shape.as_voxels() {
                // A tilemap: one square per solid tile
                let size = voxels.voxel_size();
                let (sin, cos) = rotation.sin_cos();
                for voxel in voxels.voxels() {
                    let local = voxel.center;
                    let world = (
                        center.x + local.x * cos - local.y * sin,
                        center.y + local.x * sin + local.y * cos,
                    );
                    outlines.push(outline(world, (size.x, size.y), ColliderShape::Rectangle));
                }
            } else if shape.as_compound().is_some() {
                // A tilemap with slopes: one outline per tile
                let (sin, cos) = rotation.sin_cos();
                let (width, height) = info.tile_size;
                for &((column, row), kind) in &info.tile_parts {
                    let local = ((column as f32 + 0.5) * width, (row as f32 + 0.5) * height);
                    let world = (
                        center.x + local.0 * cos - local.1 * sin,
                        center.y + local.0 * sin + local.1 * cos,
                    );
                    let shape = if kind.is_slope() {
                        ColliderShape::Slope(kind)
                    } else {
                        ColliderShape::Rectangle
                    };
                    outlines.push(outline(world, (width, height), shape));
                }
            }
        }
        outlines
    }

    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// Total number of rigid bodies in the physics world (including any no
    /// longer mapped to an entity - useful to detect leaks).
    /// How many bodies the entities have (the body joints hold things to
    /// the world with isn't counted).
    pub fn rigid_body_count(&self) -> usize {
        self.world.bodies.len() - usize::from(self.world_anchor.is_some())
    }

    pub fn has_rigid_body(&self, entity_id: Uuid) -> bool {
        self.bodies.contains_key(&entity_id)
    }

    pub fn has_collider(&self, entity_id: Uuid) -> bool {
        self.bodies
            .get(&entity_id)
            .is_some_and(|info| info.colliders().next().is_some())
    }

    fn body(&self, entity_id: Uuid) -> Option<&RigidBody> {
        let info = self.bodies.get(&entity_id)?;
        self.world.bodies.get(info.body)
    }

    fn body_mut(&mut self, entity_id: Uuid) -> Option<&mut RigidBody> {
        let info = self.bodies.get(&entity_id)?;
        self.world.bodies.get_mut(info.body)
    }

    /// Attract bodies with `has_gravity` towards every `creates_gravity`
    /// entity: acceleration `gravity_strength / distance²`, towards the
    /// source's body center (or where it is in the world if it has no
    /// body).
    fn apply_gravity_fields(&mut self, scene: &Scene) {
        let sources: Vec<(Uuid, Vector, f32)> = scene
            .entities
            .values()
            .filter(|entity| attr_bool(entity, "creates_gravity", false))
            .map(|entity| {
                let position = self.body(entity.id).map_or_else(
                    || {
                        let world = scene.world_transform_of(entity);
                        Vector::new(world.x, world.y)
                    },
                    |rb| rb.translation(),
                );
                let strength =
                    attr_float(entity, "gravity_strength", DEFAULT_GRAVITY_FIELD_STRENGTH);
                (entity.id, position, strength)
            })
            .collect();
        if sources.is_empty() {
            return;
        }

        for (id, info) in &self.bodies {
            if !info.affected_by_gravity {
                continue;
            }
            let Some(rb) = self.world.bodies.get_mut(info.body) else {
                continue;
            };
            if !rb.is_dynamic() {
                continue;
            }
            let position = rb.translation();
            let mut acceleration = Vector::ZERO;
            for (source_id, source_position, strength) in &sources {
                if source_id == id {
                    continue;
                }
                let offset = *source_position - position;
                let distance = offset.length().max(MIN_GRAVITY_FIELD_DISTANCE);
                acceleration += offset.normalize_or_zero() * (strength / (distance * distance));
            }
            let force = acceleration * rb.mass();
            rb.add_force(force, true);
        }
    }
}

fn new_world(gravity: Vector, time_step: f32) -> PhysicsWorld {
    PhysicsWorld {
        gravity,
        integration_parameters: IntegrationParameters {
            dt: time_step,
            // The engine works in pixels; typical sprites are ~100px. This
            // scales rapier's internal tolerances (sleep thresholds, allowed
            // penetration, prediction distance) accordingly - without it,
            // large slow-moving bodies fall asleep mid-motion.
            length_unit: 100.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Collider centered on the body origin. The shape comes from the
/// `collider_shape` attribute ("circle", "rounded" or "rectangle", default
/// rectangle): circles fit inside the body size, rounded rectangles fill it
/// with corners rounded by [`ROUNDED_CORNER_FRACTION`] of its shorter side.
/// Entities with no known size get a small ball so they still collide.
fn collider_builder(entity: &Entity, size: Option<(f32, f32)>) -> ColliderBuilder {
    let Some((width, height)) = size.filter(|(w, h)| *w > 0.0 && *h > 0.0) else {
        return ColliderBuilder::ball(0.5);
    };
    let shape = match entity.attribute("collider_shape").map(|a| &a.value) {
        Some(AttributeValue::String(shape)) => shape.to_ascii_lowercase(),
        _ => String::new(),
    };
    match shape.as_str() {
        "circle" => ColliderBuilder::ball(width.min(height) / 2.0),
        "rounded" => {
            let radius = width.min(height) * ROUNDED_CORNER_FRACTION;
            ColliderBuilder::round_cuboid(width / 2.0 - radius, height / 2.0 - radius, radius)
        }
        _ => ColliderBuilder::cuboid(width / 2.0, height / 2.0),
    }
}

/// Collision filtering from two attributes: `collision_layer` (Integer from
/// 1 to 32, default 1) and `collides_with` (String of comma-separated layer
/// numbers; empty or missing means every layer). Two entities interact only
/// if each one's layer is in the other's `collides_with`. Invalid values are
/// replaced by the defaults and described in the returned problems.
fn collision_groups(entity: &Entity) -> (InteractionGroups, Vec<String>) {
    let mut problems = Vec::new();
    let layer_bit = |layer: i64| Group::from_bits_truncate(1 << (layer - 1));
    let layer = match entity.get_float("collision_layer") {
        None => 1,
        Some(layer) if layer.fract() == 0.0 && (1.0..=32.0).contains(&layer) => layer as i64,
        Some(layer) => {
            problems.push(format!(
                "Entity '{}': collision_layer must be a layer from 1 to 32, not {}",
                entity.name, layer
            ));
            1
        }
    };
    let filter = match entity.get_string("collides_with").map(str::trim) {
        None | Some("") => Group::ALL,
        Some(list) => {
            let layers: Result<Vec<i64>, _> = list
                .split(',')
                .map(|part| part.trim().parse::<i64>())
                .collect();
            match layers {
                Ok(layers) if layers.iter().all(|layer| (1..=32).contains(layer)) => layers
                    .into_iter()
                    .fold(Group::NONE, |groups, layer| groups | layer_bit(layer)),
                _ => {
                    problems.push(format!(
                        "Entity '{}': collides_with must list layers from 1 to 32 \
                         (like \"1,3\"), not \"{}\"; it collides with every layer",
                        entity.name, list
                    ));
                    Group::ALL
                }
            }
        }
    };
    (
        InteractionGroups::new(layer_bit(layer), filter, InteractionTestMode::And),
        problems,
    )
}

fn attr_bool(entity: &Entity, name: &str, default: bool) -> bool {
    match entity.attribute(name).map(|a| &a.value) {
        Some(AttributeValue::Boolean(value)) => *value,
        _ => default,
    }
}

fn attr_float(entity: &Entity, name: &str, default: f32) -> f32 {
    match entity.attribute(name).map(|a| &a.value) {
        Some(AttributeValue::Float(value)) if value.is_finite() => *value,
        Some(AttributeValue::Integer(value)) => *value as f32,
        _ => default,
    }
}

/// Whether an entity of `scene` gets a carried body (see
/// `BodyInfo::carried`): a fixed or kinematic one, or a tilemap, under a
/// parent; a character moves on its own, like a dynamic body.
fn is_carried(scene: &Scene, entity: &Entity) -> bool {
    scene.parent(entity).is_some()
        && (entity.tilemap.is_some()
            || (!attr_bool(entity, "is_character", false)
                && (!attr_bool(entity, "is_movable", false)
                    || attr_bool(entity, "is_kinematic", false))))
}

/// Where a body put its entity: its `x`/`y` (and the optional `position`
/// Vector2 attribute), and its `rotation` when the body turns.
fn write_pose(
    entity: &mut Entity,
    (x, y): (f32, f32),
    rotation: Option<f32>,
    position_attr: Option<Uuid>,
) {
    let _ = entity.set_x(x);
    let _ = entity.set_y(y);
    if let Some(position_attr) = position_attr {
        let _ = entity.modify_attribute(
            position_attr,
            None,
            None,
            Some(AttributeValue::Vector2(x, y)),
        );
    }
    if let Some(degrees) = rotation {
        set_float_attribute(entity, "rotation", degrees);
    }
}

/// Set a Float attribute, creating it if the entity doesn't have it yet.
fn set_float_attribute(entity: &mut Entity, name: &str, value: f32) {
    match entity.attribute(name).map(|a| a.id) {
        Some(id) => {
            let _ = entity.modify_attribute(id, None, None, Some(AttributeValue::Float(value)));
        }
        None => {
            let _ =
                entity.create_attribute(name, AttributeType::Float, AttributeValue::Float(value));
        }
    }
}

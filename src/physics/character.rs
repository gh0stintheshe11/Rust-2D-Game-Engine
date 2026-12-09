//! Characters: bodies that walk, jump and stand on slopes, moved before
//! every step by their velocity and gravity, through the world, with
//! rapier's kinematic character controller (see
//! [`PhysicsEngine::character_state`]).

use rapier2d::control::{CharacterCollision, CharacterLength, KinematicCharacterController};
use rapier2d::parry::query::ShapeCastOptions;
use rapier2d::prelude::*;
use uuid::Uuid;

use super::{ONE_WAY_ALLOWED_ANGLE, PhysicsEngine, attr_float, is_one_way_collider};
use crate::scene::Entity;

/// The steepest slope a character walks up, and stands on without sliding
/// down, when its `max_slope` doesn't say: degrees from flat.
pub const DEFAULT_MAX_SLOPE: f32 = 50.0;

/// How far below its feet a walking character follows the ground (over
/// the top of a slope, down a step) when its `ground_snap` doesn't say:
/// this much of its height.
pub const DEFAULT_GROUND_SNAP: f32 = 0.25;

/// The gap a character keeps from what it touches, in world units.
const SKIN: f32 = 0.5;

/// The gap rapier's controller keeps between the character grown by its
/// skin and what it touches (see `skinned`): a little, so it doesn't
/// start its casts touching.
const CONTACT_GAP: f32 = 0.01;

/// Ground this much farther under a character's feet than its skin is
/// still stood on.
const FLOOR_REACH: f32 = 1.0;

/// How far a walking character is lifted off the ground before it moves
/// along it, and put back after: a move grazing the ground meets the
/// corners where tiles meet.
const LIFT: f32 = 1.0;

/// Half the height of the box across a character's feet that lands on
/// one-way platforms.
const FEET_HALF_HEIGHT: f32 = 0.5;

/// Something a character touched: the entity, and the normal of its
/// surface there, pointing out of it, toward the character: `(0, -1)` on
/// flat ground (+y is down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub entity_id: Uuid,
    pub normal: (f32, f32),
}

/// What a character touched in the last step (see
/// [`PhysicsEngine::character_state`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CharacterState {
    /// The ground under its feet, sloping at most its `max_slope`
    pub floor: Option<Touch>,
    /// A wall it ran into, or a slope too steep to walk up
    pub wall: Option<Touch>,
    /// What it bumped its head on
    pub ceiling: Option<Touch>,
}

/// A character body's settings and motion (see `BodyInfo::character`).
#[derive(Clone, Debug)]
pub(super) struct Character {
    /// What it moves at, in units per second: what scripts set, which
    /// gravity adds to in the air and what it runs into takes from
    pub(super) velocity: Vector,
    /// Multiplies the world's gravity: 0 without `has_gravity`
    pub(super) gravity_scale: f32,
    controller: KinematicCharacterController,
    /// The cosine of its `max_slope`: a surface whose normal points up at
    /// least this much is ground, down at least this much a ceiling
    floor_cos: f32,
    /// How far down it follows the ground while walking
    snap: f32,
    /// How high a step it walks up
    step: f32,
    pub(super) state: CharacterState,
    /// Its collider's mass: what impulses change its velocity by, and
    /// what it pushes bodies with
    pub(super) mass: f32,
}

impl Character {
    /// A character as the entity's attributes say (`max_slope`,
    /// `step_height`, `ground_snap`), `height` tall.
    pub(super) fn new(entity: &Entity, gravity_scale: f32, height: f32) -> Self {
        let max_slope = attr_float(entity, "max_slope", DEFAULT_MAX_SLOPE)
            .clamp(0.0, 89.0)
            .to_radians();
        let step = attr_float(entity, "step_height", 0.0).max(0.0);
        let snap = attr_float(entity, "ground_snap", height * DEFAULT_GROUND_SNAP).max(0.0);
        let controller = KinematicCharacterController {
            up: Vector::new(0.0, -1.0),
            offset: CharacterLength::Absolute(CONTACT_GAP),
            slide: true,
            // Its own (see move_character): rapier's looks for room up the
            // side of the step it touches, which it finds taken
            autostep: None,
            // Rapier's 2D controller measures slopes by a signed angle: a
            // wall facing left is ground to it, which it neither slides
            // down nor stops at. So it slides along everything, and
            // move_character tells ground from walls itself
            max_slope_climb_angle: std::f32::consts::PI + 0.1,
            min_slope_slide_angle: -std::f32::consts::PI - 0.1,
            // Its own (see move_character): rapier's lets go of the ground
            // over the top of a slope
            snap_to_ground: None,
            // How far it's pushed off what it slides along: more than the
            // gap kept, so its next casts don't start touching it (a cast
            // starting within its gap hits at once, even along a wall)
            normal_nudge_factor: 2.0 * CONTACT_GAP,
        };
        Self {
            velocity: Vector::ZERO,
            gravity_scale,
            controller,
            floor_cos: max_slope.cos() - 1.0e-4,
            snap,
            step,
            state: CharacterState::default(),
            mass: 1.0,
        }
    }
}

/// A character's collider grown by its skin, less the contact gap, which
/// it moves as: a box becomes a box with rounded corners. A shape that
/// can't grow stays as it is.
fn skinned(shape: &dyn Shape) -> SharedShape {
    let skin = SKIN - CONTACT_GAP;
    if let Some(cuboid) = shape.as_cuboid() {
        let half = cuboid.half_extents;
        SharedShape::round_cuboid(half.x, half.y, skin)
    } else if let Some(round) = shape.as_round_cuboid() {
        let half = round.inner_shape.half_extents;
        SharedShape::round_cuboid(half.x, half.y, round.border_radius + skin)
    } else if let Some(ball) = shape.as_ball() {
        SharedShape::ball(ball.radius + skin)
    } else {
        SharedShape(shape.clone_dyn().into())
    }
}

impl PhysicsEngine {
    /// Where a character is after the last step: what it stands on, ran
    /// into and bumped its head on. `None` for an entity that isn't one.
    pub fn character_state(&self, entity_id: Uuid) -> Option<CharacterState> {
        let info = self.bodies.get(&entity_id)?;
        info.character.as_ref().map(|character| character.state)
    }

    /// Before a step: every character moves (see `move_character`).
    pub(super) fn move_characters(&mut self) {
        if self.characters.is_empty() {
            return;
        }
        let characters = std::mem::take(&mut self.characters);
        for id in &characters {
            self.move_character(*id);
        }
        self.characters = characters;
    }

    /// Move a character for a step: its velocity, with gravity added,
    /// takes it as far as it goes, rapier's controller sliding it along
    /// what it runs into, up steps up to its `step_height`, and pushing
    /// dynamic bodies. On the ground and not leaving it (walking, when it
    /// falls with gravity), it goes along the ground at its horizontal
    /// speed, up and down slopes up to its `max_slope`, follows the ground
    /// down to its `ground_snap` under its feet, and goes along with the
    /// kinematic body it stands on. One-way platforms hold it only when it
    /// comes down onto them, unless it drops through them. What it ran
    /// into takes the part of its velocity going into it away: the ground
    /// its fall, a ceiling its rise, a wall its run. Its body reaches the
    /// new place during the step.
    fn move_character(&mut self, id: Uuid) {
        let dt = self.time_step;
        let Some(info) = self.bodies.get(&id) else {
            return;
        };
        let (body, collider) = (info.body, info.collider);
        let Some(character) = &info.character else {
            return;
        };
        let Some(rb) = self.world.bodies.get(body).filter(|rb| rb.is_enabled()) else {
            return;
        };
        let start = rb.translation();
        let gravity = self.world.gravity * character.gravity_scale;
        let mut velocity = character.velocity + gravity * dt;
        let was_on = character.state.floor;
        let controller = character.controller;
        let (floor_cos, snap, step, mass) = (
            character.floor_cos,
            character.snap,
            character.step,
            character.mass,
        );
        let dropping = self.dropping.contains(&body);
        let Some(collider) = collider.and_then(|handle| self.world.colliders.get(handle)) else {
            // Nothing to collide with: it goes where its velocity takes it
            let next = start + velocity * dt;
            self.finish_character_move(id, body, next, velocity, CharacterState::default());
            return;
        };
        // Where its body is: a collider's position follows during the next
        // step, so after a teleport it's still the old one
        let pose = match collider.position_wrt_parent() {
            Some(local) => *rb.position() * *local,
            None => *rb.position(),
        };
        let groups = collider.collision_groups();
        // It moves as its collider grown by its skin, which touches what it
        // meets: parry's casts against voxels (tilemaps) don't keep a gap
        let body_shape = collider.shared_shape().clone();
        let shape = skinned(&*body_shape);
        let (up, down) = (Vector::new(0.0, -1.0), Vector::new(0.0, 1.0));
        let cast = |distance: f32, gap: f32| ShapeCastOptions {
            target_distance: gap,
            stop_at_penetration: false,
            max_time_of_impact: distance,
            compute_impact_geometry_on_penetration: true,
        };
        let at =
            |translation: Vector| Pose::from_parts(pose.translation + translation, pose.rotation);

        // Walking: on the ground and not jumping off it, for a character
        // that falls (not one seen from above). The kinematic body it walks
        // on takes it along
        let walking = gravity.y > 0.0 && velocity.y >= 0.0 && was_on.is_some();
        let platform = was_on
            .filter(|_| walking)
            .and_then(|floor| self.bodies.get(&floor.entity_id))
            .map(|info| info.body)
            .filter(|floor_body| {
                self.world
                    .bodies
                    .get(*floor_body)
                    .is_some_and(|floor_rb| floor_rb.is_kinematic())
            });
        let carry = platform
            .and_then(|floor_body| self.world.bodies.get(floor_body))
            .map_or(Vector::ZERO, |floor_rb| floor_rb.linvel() * dt);

        // The move, through what isn't a one-way platform
        let dispatcher = self.world.narrow_phase.query_dispatcher();
        let solid = |_: ColliderHandle, collider: &Collider| !is_one_way_collider(collider);
        let solid_filter = QueryFilter::default()
            .exclude_sensors()
            .exclude_rigid_body(body)
            .groups(groups)
            .predicate(&solid);
        let queries = self.world.broad_phase.as_query_pipeline(
            dispatcher,
            &self.world.bodies,
            &self.world.colliders,
            solid_filter,
        );
        // Its own casts go with its collider, which keeps its skin from
        // what it touches (casts grazing what they start next to hit it)
        // and stop its skin short of what they meet: how far it can go
        // `direction`, up to `distance`, and what it meets
        let room = |from: Vector, direction: Vector, distance: f32| {
            queries
                .cast_shape(
                    &at(from),
                    direction,
                    &*body_shape,
                    cast(distance + SKIN, 0.0),
                )
                .map(|(handle, hit)| (hit.time_of_impact - SKIN, handle, hit.normal1))
        };
        let mut collisions: Vec<CharacterCollision> = Vec::new();
        let mut translation = if let (true, Some(floor)) = (walking, was_on) {
            // Along the ground: as fast across on a slope as on the flat
            let slope = if floor.normal.1 < -1.0e-3 {
                -floor.normal.0 / floor.normal.1
            } else {
                0.0
            };
            let along = Vector::new(velocity.x * dt, velocity.x * dt * slope);
            // ...lifted off it (as far as there's room), then put back down
            // on it, followed down a slope or a step, or over the top of a
            // slope it went up; off the ground, it falls from where it was
            let walk = |lift: f32, collisions: &mut Vec<CharacterCollision>| {
                let lift =
                    room(Vector::ZERO, up, lift).map_or(lift, |(free, ..)| free.clamp(0.0, lift));
                let lifted = up * lift;
                let mut hits = Vec::new();
                let mut moved = controller
                    .move_shape(dt, &queries, &*shape, &at(lifted), along, |hit| {
                        hits.push(hit)
                    })
                    .translation;
                // It walks up slopes it can walk up only: it stops at what
                // isn't ground, which it would slide along
                if let Some(stop) = hits.iter().position(|hit| -hit.hit.normal1.y < floor_cos) {
                    moved = hits[stop].translation_applied;
                    hits.truncate(stop + 1);
                } else if let Some(slope) = hits.last().map(|hit| hit.hit.normal1)
                    && slope.y < -1.0e-3
                    && (along.x - moved.x).abs() > 1.0e-3
                {
                    // Onto a slope, sliding along it slowed it down: the
                    // rest of the way across, it goes along that slope
                    let rest = along.x - moved.x;
                    let along_slope = Vector::new(rest, rest * (-slope.x / slope.y));
                    let mut more = Vec::new();
                    let further = controller
                        .move_shape(
                            dt,
                            &queries,
                            &*shape,
                            &at(lifted + moved),
                            along_slope,
                            |hit| more.push(hit),
                        )
                        .translation;
                    if let Some(stop) = more.iter().position(|hit| -hit.hit.normal1.y < floor_cos) {
                        moved += more[stop].translation_applied;
                        more.truncate(stop + 1);
                    } else {
                        moved += further;
                    }
                    hits.extend(more);
                }
                collisions.extend(hits);
                let mut translation = lifted + moved;
                match room(translation, down, lift + snap + moved.y.abs()) {
                    Some((distance, _, normal)) if -normal.y >= floor_cos => {
                        translation.y += distance;
                    }
                    _ => translation.y += lift,
                }
                translation
            };
            // A little, so its move doesn't graze the ground: it'd meet the
            // corners where the ground's tiles meet
            let mut walked = Vec::new();
            let translation = walk(LIFT, &mut walked);
            // Stopped by a wall: up a step, if it's low enough, and the
            // step's further
            let blocked = walked.iter().any(|hit| {
                let normal = hit.hit.normal1;
                -normal.y < floor_cos && normal.y < floor_cos
            });
            let mut stepped = Vec::new();
            let up_step = (blocked && step > LIFT).then(|| walk(step, &mut stepped));
            match up_step {
                Some(over)
                    if (over.x - translation.x).abs() > 1.0e-3
                        && over.x.abs() > translation.x.abs() =>
                {
                    collisions = stepped;
                    over
                }
                _ => {
                    collisions = walked;
                    translation
                }
            }
        } else {
            controller
                .move_shape(dt, &queries, &*shape, &pose, velocity * dt, |hit| {
                    collisions.push(hit)
                })
                .translation
        };
        let entity_of = |handle: ColliderHandle| {
            self.world
                .colliders
                .get(handle)
                .map(|collider| Uuid::from_u128(collider.user_data))
        };

        // What it ran into, and the ground it's on unless it's rising
        let mut state = CharacterState::default();
        for collision in &collisions {
            let normal = collision.hit.normal1;
            let Some(entity_id) = entity_of(collision.handle) else {
                continue;
            };
            let touch = Touch {
                entity_id,
                normal: (normal.x, normal.y),
            };
            if normal.y >= floor_cos {
                state.ceiling = Some(touch);
            } else if -normal.y < floor_cos {
                state.wall = Some(touch);
            }
        }
        if velocity.y >= 0.0 {
            // Rays down from under its feet, in the middle and at the
            // corners, give the ground's slope: a shape cast's normal can be
            // a corner's, where two tiles meet. The shape finds what they
            // miss
            let feet = body_shape.compute_aabb(&at(translation));
            let inset = (feet.half_extents().x - 1.0).max(0.0);
            let middle = feet.center().x;
            let reach = 1.0 + SKIN + FLOOR_REACH;
            let ground = [middle, middle - inset, middle + inset]
                .into_iter()
                .filter_map(|ray_x| {
                    let ray = Ray::new(Vector::new(ray_x, feet.maxs.y - 1.0), down);
                    queries.cast_ray_and_get_normal(&ray, reach, true)
                })
                .filter(|(_, hit)| -hit.normal.y >= floor_cos)
                .min_by(|(_, a), (_, b)| a.time_of_impact.total_cmp(&b.time_of_impact))
                .map(|(handle, hit)| (handle, hit.normal))
                .or_else(|| {
                    room(translation, down, FLOOR_REACH)
                        .filter(|(_, _, normal)| -normal.y >= floor_cos)
                        .map(|(_, handle, normal)| (handle, normal))
                });
            if let Some((handle, normal)) = ground
                && let Some(entity_id) = entity_of(handle)
            {
                state.floor = Some(Touch {
                    entity_id,
                    normal: (normal.x, normal.y),
                });
            }
        }

        // One-way platforms hold it when its feet come down onto them from
        // above: a box across its feet goes down from where they were, at
        // where it went across, skipping the platforms it's inside of, and
        // stops its skin above the first it meets
        if !dropping && velocity.y >= 0.0 && translation.y >= 0.0 {
            let start_feet = body_shape.compute_aabb(&pose);
            let sole = Cuboid::new(Vector::new(
                (start_feet.half_extents().x - SKIN).max(SKIN),
                FEET_HALF_HEIGHT,
            ));
            let sole_from = Pose::from_translation(Vector::new(
                pose.translation.x + translation.x,
                start_feet.maxs.y - FEET_HALF_HEIGHT,
            ));
            let landing = |_: ColliderHandle, collider: &Collider| {
                is_one_way_collider(collider)
                    && !dispatcher
                        .intersection_test(
                            &sole_from.inv_mul(collider.position()),
                            &sole,
                            collider.shape(),
                        )
                        .is_ok_and(|test| test.intersecting)
            };
            let filter = QueryFilter::default()
                .exclude_rigid_body(body)
                .groups(groups)
                .predicate(&landing);
            let platforms = self.world.broad_phase.as_query_pipeline(
                dispatcher,
                &self.world.bodies,
                &self.world.colliders,
                filter,
            );
            let reach = translation.y + SKIN + FLOOR_REACH;
            if let Some((handle, hit)) =
                platforms.cast_shape(&sole_from, down, &sole, cast(reach, 0.0))
                && -hit.normal1.y >= ONE_WAY_ALLOWED_ANGLE.cos()
                && let Some(entity_id) = entity_of(handle)
            {
                translation.y = translation.y.min(hit.time_of_impact - SKIN);
                state.floor = Some(Touch {
                    entity_id,
                    normal: (hit.normal1.x, hit.normal1.y),
                });
            }
        }

        // The kinematic body it walks on takes it along, as far as nothing
        // else is in the way: after the rest, which went by where it is now
        if let Some(floor_body) = platform
            && carry != Vector::ZERO
        {
            let not_platform = |_: ColliderHandle, collider: &Collider| {
                !is_one_way_collider(collider) && collider.parent() != Some(floor_body)
            };
            let filter = solid_filter.predicate(&not_platform);
            let others = self.world.broad_phase.as_query_pipeline(
                dispatcher,
                &self.world.bodies,
                &self.world.colliders,
                filter,
            );
            translation += controller
                .move_shape(dt, &others, &*shape, &at(translation), carry, |_| {})
                .translation;
        }

        // What it ran into stops what goes into it: the ground its fall, a
        // ceiling its rise, a wall its run (only that: running into a slope
        // too steep to walk up doesn't send it up the slope)
        if state.floor.is_some() && velocity.y > 0.0 {
            velocity.y = 0.0;
        }
        if state.ceiling.is_some() && velocity.y < 0.0 {
            velocity.y = 0.0;
        }
        if let Some(wall) = state.wall
            && velocity.x * wall.normal.0 < 0.0
        {
            velocity.x = 0.0;
        }

        // It pushes the dynamic bodies it ran into
        if !collisions.is_empty() {
            let mut queries = self.world.broad_phase.as_query_pipeline_mut(
                dispatcher,
                &mut self.world.bodies,
                &mut self.world.colliders,
                solid_filter,
            );
            controller.solve_character_collision_impulses(
                dt,
                &mut queries,
                &*shape,
                mass,
                &collisions,
            );
        }
        self.finish_character_move(id, body, start + translation, velocity, state);
    }

    /// A character's body goes to `next` during the step, and it keeps its
    /// new velocity and what it touched.
    fn finish_character_move(
        &mut self,
        id: Uuid,
        body: RigidBodyHandle,
        next: Vector,
        velocity: Vector,
        state: CharacterState,
    ) {
        if next.is_finite()
            && let Some(rb) = self.world.bodies.get_mut(body)
        {
            rb.set_next_kinematic_translation(next);
        }
        if let Some(character) = self
            .bodies
            .get_mut(&id)
            .and_then(|info| info.character.as_mut())
        {
            character.velocity = if velocity.is_finite() {
                velocity
            } else {
                Vector::ZERO
            };
            character.state = state;
        }
    }
}

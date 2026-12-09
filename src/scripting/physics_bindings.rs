use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Table, Value};
use uuid::Uuid;

use super::audio_bindings::{bool_option, number_option, option_error, options};
use super::{LuaScripting, parse_uuid};
use crate::physics::{CharacterState, JointKind, JointSpec, PhysicsEngine, QueryOptions, Touch};
use crate::scene::SceneManager;

/// `add_joint`'s settings for a joint of `kind`: its options table read
/// (see `JointSpec`). Read before anything is borrowed: reading a table can
/// run Lua code.
fn joint_options(kind: JointKind, table: Option<Table>) -> mlua::Result<JointSpec> {
    const F: &str = "add_joint";
    let mut spec = JointSpec::new(kind);
    for (key, value) in options(F, table)? {
        let number = |value| number_option(F, &key, value);
        match key.as_str() {
            "x" => spec.anchor[0] = Some(number(value)?),
            "y" => spec.anchor[1] = Some(number(value)?),
            "to_x" => spec.offset.0 = number(value)?,
            "to_y" => spec.offset.1 = number(value)?,
            "length" => spec.length = Some(number(value)?),
            "min" => spec.limits[0] = Some(number(value)?),
            "max" => spec.limits[1] = Some(number(value)?),
            "angle" => spec.angle = number(value)?,
            "motor_speed" => spec.motor_speed = Some(number(value)?),
            "motor_force" => spec.motor_force = Some(number(value)?),
            "stiffness" => spec.stiffness = number(value)?,
            "damping" => spec.damping = number(value)?,
            "collide" => spec.collide = bool_option(F, &key, value)?,
            unknown => {
                return Err(option_error(
                    F,
                    format!(
                        "unknown option '{}' (expected x, y, to_x, to_y, length, min, max, \
                         angle, motor_speed, motor_force, stiffness, damping, collide)",
                        unknown
                    ),
                ));
            }
        }
    }
    Ok(spec)
}

/// The options of `query_point`, `query_rect` and `query_circle`: what the
/// physics query looks at, and the tag found entities must have. Read before
/// anything is borrowed: reading a table can run Lua code.
fn query_options(
    function: &str,
    table: Option<Table>,
) -> mlua::Result<(QueryOptions, Option<String>)> {
    let error = |message: String| mlua::Error::external(format!("{}: {}", function, message));
    let mut options = QueryOptions::default();
    let mut tag = None;
    let Some(table) = table else {
        return Ok((options, tag));
    };
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = key else {
            return Err(error("option names must be strings".to_string()));
        };
        match (key.to_str()?.as_ref(), value) {
            ("sensors", Value::Boolean(sensors)) => options.sensors = sensors,
            ("exclude", Value::String(id)) => {
                options.exclude = Some(parse_uuid(&id.to_str()?, "entity")?)
            }
            ("tag", Value::String(name)) => tag = Some(name.to_str()?.to_string()),
            (key, _) => {
                return Err(error(format!(
                    "unknown or invalid option '{}' (expected sensors, exclude, tag)",
                    key
                )));
            }
        }
    }
    Ok((options, tag))
}

/// Ids of found entities, as strings, keeping those with `tag` (if given)
/// in the playing scene.
fn found(manager: &SceneManager, ids: Vec<Uuid>, tag: Option<&str>) -> Vec<String> {
    let scene = manager.get_active_scene();
    ids.into_iter()
        .filter(|id| match tag {
            None => true,
            Some(tag) => scene
                .and_then(|scene| scene.get_entity(*id).ok())
                .is_some_and(|entity| entity.has_tag(tag)),
        })
        .map(|id| id.to_string())
        .collect()
}

impl LuaScripting {
    pub(crate) fn register_physics_bindings(
        &mut self,
        physics_engine: &Rc<RefCell<PhysicsEngine>>,
        scene_manager: &Rc<RefCell<SceneManager>>,
    ) -> Result<(), mlua::Error> {
        let globals = self.lua.globals();

        let physics = Rc::clone(physics_engine);
        let set_velocity =
            self.lua
                .create_function(move |_, (entity_id, x, y): (String, f32, f32)| {
                    let mut physics = physics.borrow_mut();
                    let uuid = parse_uuid(&entity_id, "entity")?;
                    if !physics.has_rigid_body(uuid) {
                        return Err(mlua::Error::external(format!(
                            "Entity '{}' not found in physics engine",
                            uuid
                        )));
                    }
                    physics.set_velocity(uuid, (x, y));
                    Ok(())
                })?;
        globals.set("set_velocity", set_velocity)?;

        // get_velocity(entity_id) -> vx, vy: the body's velocity, px/s (+y
        // is down), e.g. to change one direction and keep the other
        let physics = Rc::clone(physics_engine);
        let get_velocity = self.lua.create_function(move |_, entity_id: String| {
            let uuid = parse_uuid(&entity_id, "entity")?;
            physics.borrow().get_velocity(uuid).ok_or_else(|| {
                mlua::Error::external(format!("Entity '{}' not found in physics engine", uuid))
            })
        })?;
        globals.set("get_velocity", get_velocity)?;

        // drop_through_platforms(entity_id) -> whether the body falls
        // through the one-way platforms it stands on, until it's clear of
        // them (press down to drop); on solid ground nothing happens (false)
        let physics = Rc::clone(physics_engine);
        let drop_through_platforms = self.lua.create_function(move |_, entity_id: String| {
            let uuid = parse_uuid(&entity_id, "entity")?;
            let mut physics = physics.borrow_mut();
            if !physics.has_rigid_body(uuid) {
                return Err(mlua::Error::external(format!(
                    "Entity '{}' not found in physics engine",
                    uuid
                )));
            }
            Ok(physics.drop_through_platforms(uuid))
        })?;
        globals.set("drop_through_platforms", drop_through_platforms)?;

        // is_on_floor(entity_id), is_on_wall(entity_id),
        // is_on_ceiling(entity_id) -> whether a character stood on the
        // ground, ran into a wall, or bumped its head in the last physics
        // step; false for what isn't a character
        type Part = fn(&CharacterState) -> Option<Touch>;
        let parts: [(&str, Part); 3] = [
            ("is_on_floor", |state| state.floor),
            ("is_on_wall", |state| state.wall),
            ("is_on_ceiling", |state| state.ceiling),
        ];
        for (name, part) in parts {
            let physics = Rc::clone(physics_engine);
            let function = self.lua.create_function(move |_, entity_id: String| {
                let uuid = parse_uuid(&entity_id, "entity")?;
                let state = physics.borrow().character_state(uuid);
                Ok(state.as_ref().and_then(part).is_some())
            })?;
            globals.set(name, function)?;
        }

        // get_floor(entity_id), get_wall(entity_id) -> {id, normal_x,
        // normal_y}: what a character stands on or ran into, and the
        // normal of its surface (pointing out of it); nil if nothing
        let parts: [(&str, Part); 2] = [
            ("get_floor", |state| state.floor),
            ("get_wall", |state| state.wall),
        ];
        for (name, part) in parts {
            let physics = Rc::clone(physics_engine);
            let function = self.lua.create_function(move |lua, entity_id: String| {
                let uuid = parse_uuid(&entity_id, "entity")?;
                let touch = physics
                    .borrow()
                    .character_state(uuid)
                    .as_ref()
                    .and_then(part);
                let Some(touch) = touch else {
                    return Ok(Value::Nil);
                };
                let table = lua.create_table()?;
                table.set("id", touch.entity_id.to_string())?;
                table.set("normal_x", touch.normal.0)?;
                table.set("normal_y", touch.normal.1)?;
                Ok(Value::Table(table))
            })?;
            globals.set(name, function)?;
        }

        let physics = Rc::clone(physics_engine);
        let apply_force =
            self.lua
                .create_function(move |_, (entity_id, x, y): (String, f32, f32)| {
                    let mut physics = physics.borrow_mut();
                    let uuid = parse_uuid(&entity_id, "entity")?;
                    if !physics.has_rigid_body(uuid) {
                        return Err(mlua::Error::external(format!(
                            "Entity '{}' not found in physics engine",
                            uuid
                        )));
                    }
                    physics.apply_force(uuid, (x, y));
                    Ok(())
                })?;
        globals.set("apply_force", apply_force)?;

        // set_angular_velocity(entity_id, radians_per_second); +y is down,
        // so positive values spin clockwise on screen
        let physics = Rc::clone(physics_engine);
        let set_angular_velocity =
            self.lua
                .create_function(move |_, (entity_id, velocity): (String, f32)| {
                    let mut physics = physics.borrow_mut();
                    let uuid = parse_uuid(&entity_id, "entity")?;
                    if !physics.has_rigid_body(uuid) {
                        return Err(mlua::Error::external(format!(
                            "Entity '{}' not found in physics engine",
                            uuid
                        )));
                    }
                    physics.set_angular_velocity(uuid, velocity);
                    Ok(())
                })?;
        globals.set("set_angular_velocity", set_angular_velocity)?;

        let physics = Rc::clone(physics_engine);
        let apply_impulse =
            self.lua
                .create_function(move |_, (entity_id, x, y): (String, f32, f32)| {
                    let mut physics = physics.borrow_mut();
                    let uuid = parse_uuid(&entity_id, "entity")?;
                    if !physics.has_rigid_body(uuid) {
                        return Err(mlua::Error::external(format!(
                            "Entity '{}' not found in physics engine",
                            uuid
                        )));
                    }
                    physics.apply_impulse(uuid, (x, y));
                    Ok(())
                })?;
        globals.set("apply_impulse", apply_impulse)?;

        let physics = Rc::clone(physics_engine);
        let manager = Rc::clone(scene_manager);
        let add_entity_to_physics_engine =
            self.lua.create_function(move |_, entity_id: String| {
                let uuid = parse_uuid(&entity_id, "entity")?;
                let manager = manager.borrow();
                if let Some(active_scene) = manager.get_active_scene()
                    && let Some(entity) = active_scene.entities.get(&uuid)
                {
                    physics.borrow_mut().add_entity(entity);
                    return Ok(());
                }
                Err(mlua::Error::external(format!(
                    "Entity '{}' not found in active scene",
                    uuid
                )))
            })?;
        globals.set("add_entity_to_physics_engine", add_entity_to_physics_engine)?;

        let physics = Rc::clone(physics_engine);
        let remove_entity_from_physics_engine =
            self.lua.create_function(move |_, entity_id: String| {
                let uuid = parse_uuid(&entity_id, "entity")?;
                physics.borrow_mut().remove_entity(uuid);
                Ok(())
            })?;
        globals.set(
            "remove_entity_from_physics_engine",
            remove_entity_from_physics_engine,
        )?;

        // get_colliding_entities(entity_id) -> array of entity id strings.
        // Returns an empty table for entities not in the physics engine.
        let physics = Rc::clone(physics_engine);
        let get_colliding_entities = self.lua.create_function(move |lua, entity_id: String| {
            let uuid = parse_uuid(&entity_id, "entity")?;
            let colliding = physics.borrow().get_colliding_entities(uuid);
            let table = lua.create_table()?;
            for (index, id) in colliding.iter().enumerate() {
                table.set(index + 1, id.to_string())?;
            }
            Ok(table)
        })?;
        globals.set("get_colliding_entities", get_colliding_entities)?;

        // set_gravity_scale(entity_id, scale): how strongly gravity pulls the
        // entity's body (1 as usual, 0 not at all); its attribute stays
        let physics = Rc::clone(physics_engine);
        let set_gravity_scale =
            self.lua
                .create_function(move |_, (entity_id, scale): (String, f32)| {
                    let uuid = parse_uuid(&entity_id, "entity")?;
                    if !scale.is_finite() {
                        return Err(mlua::Error::external(format!(
                            "set_gravity_scale: the scale must be a finite number, got {}",
                            scale
                        )));
                    }
                    Ok(physics.borrow_mut().set_gravity_scale(uuid, scale))
                })?;
        globals.set("set_gravity_scale", set_gravity_scale)?;

        // add_joint(entity_id, other_id, kind [, options]) -> the joint's id:
        // the entity's body joined to the other's (nil: the world) where they
        // are, by a hinge, a slider, a rope, a spring or a weld
        let physics = Rc::clone(physics_engine);
        let add_joint = self.lua.create_function(
            move |_,
                  (entity_id, other_id, kind, options): (
                String,
                Option<String>,
                String,
                Option<Table>,
            )| {
                let entity = parse_uuid(&entity_id, "entity")?;
                let other = other_id.map(|id| parse_uuid(&id, "entity")).transpose()?;
                let kind = JointKind::from_name(&kind).ok_or_else(|| {
                    mlua::Error::external(format!(
                        "add_joint: unknown joint {:?} (hinge, slider, rope, spring or weld)",
                        kind
                    ))
                })?;
                let spec = joint_options(kind, options)?;
                physics
                    .borrow_mut()
                    .add_joint(entity, other, &spec)
                    .map_err(|e| mlua::Error::external(format!("add_joint: {}", e)))
            },
        )?;
        globals.set("add_joint", add_joint)?;

        // remove_joint(joint_id) -> whether there was one (cut the rope)
        let physics = Rc::clone(physics_engine);
        let remove_joint = self
            .lua
            .create_function(move |_, joint: u64| Ok(physics.borrow_mut().remove_joint(joint)))?;
        globals.set("remove_joint", remove_joint)?;

        // set_joint_motor(joint_id, speed [, force]) -> whether the joint
        // exists: a hinge's motor in degrees per second, a slider's in world
        // units per second; 0 holds it still
        let physics = Rc::clone(physics_engine);
        let set_joint_motor = self.lua.create_function(
            move |_, (joint, speed, force): (u64, f32, Option<f32>)| {
                physics
                    .borrow_mut()
                    .set_joint_motor(joint, speed, force)
                    .map_err(|e| mlua::Error::external(format!("set_joint_motor: {}", e)))
            },
        )?;
        globals.set("set_joint_motor", set_joint_motor)?;

        // get_joint(entity_id) -> the id of the joint the entity's `joint`
        // attributes made, or nil
        let physics = Rc::clone(physics_engine);
        let get_joint = self.lua.create_function(move |_, entity_id: String| {
            let entity = parse_uuid(&entity_id, "entity")?;
            Ok(physics.borrow().entity_joint(entity))
        })?;
        globals.set("get_joint", get_joint)?;

        // set_gravity(x, y): change the global gravity (screen space: +y is down)
        let physics = Rc::clone(physics_engine);
        let set_gravity = self.lua.create_function(move |_, (x, y): (f32, f32)| {
            physics.borrow_mut().set_gravity(x, y);
            Ok(())
        })?;
        globals.set("set_gravity", set_gravity)?;

        // raycast(x1, y1, x2, y2 [, exclude_entity_id]) -> {id, x, y, distance,
        // normal_x, normal_y} of the first collider the segment hits (sensors
        // ignored), or nil
        let physics = Rc::clone(physics_engine);
        let raycast = self.lua.create_function(
            move |lua, (x1, y1, x2, y2, exclude): (f32, f32, f32, f32, Option<String>)| {
                let exclude = exclude.map(|id| parse_uuid(&id, "entity")).transpose()?;
                let hit = physics.borrow().raycast((x1, y1), (x2, y2), exclude);
                let Some(hit) = hit else {
                    return Ok(None);
                };
                let table = lua.create_table()?;
                table.set("id", hit.entity_id.to_string())?;
                table.set("x", hit.point.0)?;
                table.set("y", hit.point.1)?;
                table.set("distance", hit.distance)?;
                table.set("normal_x", hit.normal.0)?;
                table.set("normal_y", hit.normal.1)?;
                Ok(Some(table))
            },
        )?;
        globals.set("raycast", raycast)?;

        // query_point(x, y [, options]) -> ids of the entities whose
        // colliders contain the point, nearest first. Options: sensors (true
        // to find trigger zones too), exclude (an entity id), tag
        let physics = Rc::clone(physics_engine);
        let manager = Rc::clone(scene_manager);
        let query_point =
            self.lua
                .create_function(move |_, (x, y, options): (f32, f32, Option<Table>)| {
                    let (options, tag) = query_options("query_point", options)?;
                    let ids = physics.borrow().query_point((x, y), options);
                    Ok(found(&manager.borrow(), ids, tag.as_deref()))
                })?;
        globals.set("query_point", query_point)?;

        // query_rect(x, y, width, height [, options]) -> ids of the entities
        // whose colliders overlap the rectangle (x, y: its top-left corner),
        // nearest to its middle first; options as for query_point
        let physics = Rc::clone(physics_engine);
        let manager = Rc::clone(scene_manager);
        let query_rect = self.lua.create_function(
            move |_, (x, y, width, height, options): (f32, f32, f32, f32, Option<Table>)| {
                let (options, tag) = query_options("query_rect", options)?;
                let ids = physics
                    .borrow()
                    .query_rect((x, y), (width, height), options);
                Ok(found(&manager.borrow(), ids, tag.as_deref()))
            },
        )?;
        globals.set("query_rect", query_rect)?;

        // query_circle(x, y, radius [, options]) -> ids of the entities whose
        // colliders overlap the circle, nearest to its center first; options
        // as for query_point
        let physics = Rc::clone(physics_engine);
        let manager = Rc::clone(scene_manager);
        let query_circle = self.lua.create_function(
            move |_, (x, y, radius, options): (f32, f32, f32, Option<Table>)| {
                let (options, tag) = query_options("query_circle", options)?;
                let ids = physics.borrow().query_circle((x, y), radius, options);
                Ok(found(&manager.borrow(), ids, tag.as_deref()))
            },
        )?;
        globals.set("query_circle", query_circle)?;

        Ok(())
    }
}

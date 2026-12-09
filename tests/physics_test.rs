#[cfg(test)]
mod tests {
    use rust_2d_game_engine::physics::{
        ColliderShape, DEFAULT_GRAVITY, DEFAULT_TIME_STEP, PhysicsEngine, Touch,
    };
    use rust_2d_game_engine::scene::{
        AttributeType, AttributeValue, Entity, PhysicsProperties, Scene, TileCollision,
    };
    use uuid::Uuid;

    /// Physical entity with an explicit collider size (no image needed).
    fn sized_entity(
        scene: &mut Scene,
        name: &str,
        top_left: (f32, f32),
        size: (f32, f32),
        props: PhysicsProperties,
    ) -> Uuid {
        let id = scene
            .create_physical_entity(name, (top_left.0, top_left.1, 0.0), props)
            .unwrap();
        let entity = scene.get_entity_mut(id).unwrap();
        set_float(entity, "collider_width", size.0);
        set_float(entity, "collider_height", size.1);
        id
    }

    fn set_float(entity: &mut Entity, name: &str, value: f32) {
        entity
            .create_attribute(name, AttributeType::Float, AttributeValue::Float(value))
            .unwrap();
    }

    fn float_attr(scene: &Scene, id: Uuid, name: &str) -> Option<f32> {
        match scene.get_entity(id).unwrap().get_attribute_by_name(name) {
            Ok(attr) => match attr.value {
                AttributeValue::Float(v) => Some(v),
                _ => None,
            },
            Err(_) => None,
        }
    }

    fn dynamic(gravity: bool) -> PhysicsProperties {
        PhysicsProperties {
            is_movable: true,
            affected_by_gravity: gravity,
            has_collision: true,
            ..Default::default()
        }
    }

    fn fixed() -> PhysicsProperties {
        PhysicsProperties::default()
    }

    /// Run `seconds` of game time the way the runtime does: one script
    /// "frame" of `frame_dt` (here: apply `force` to `id`), then as many
    /// fixed physics steps as the accumulated time allows.
    fn simulate_frames(
        physics: &mut PhysicsEngine,
        scene: &mut Scene,
        frame_dt: f32,
        seconds: f32,
        mut each_frame: impl FnMut(&mut PhysicsEngine),
    ) {
        let mut accumulator = 0.0;
        let mut elapsed = 0.0;
        while elapsed < seconds - 1e-6 {
            physics.begin_frame(frame_dt);
            each_frame(physics);
            accumulator += frame_dt;
            while accumulator >= DEFAULT_TIME_STEP - 1e-6 {
                accumulator -= DEFAULT_TIME_STEP;
                physics.step(scene);
            }
            elapsed += frame_dt;
        }
    }

    #[test]
    fn test_initialization() {
        let physics_engine = PhysicsEngine::new();
        assert_eq!(physics_engine.get_time_step(), 1.0 / 60.0);
        assert!(physics_engine.is_empty());
    }

    #[test]
    fn test_physical_entity_creation() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics_engine = PhysicsEngine::new();

        // Create a physical entity
        let physics_props = PhysicsProperties {
            is_movable: true,
            affected_by_gravity: true,
            has_collision: true,
            ..Default::default()
        };

        let entity_id = scene
            .create_physical_entity("test_entity", (0.0, 10.0, 0.0), physics_props)
            .unwrap();

        // Add entity to physics engine
        let entity = scene.get_entity(entity_id).unwrap();
        physics_engine.add_entity(entity);

        assert!(physics_engine.has_rigid_body(entity_id));
        assert!(physics_engine.has_collider(entity_id));
    }

    #[test]
    fn test_gravity_simulation() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics_engine = PhysicsEngine::new();

        // Create a physical entity affected by gravity
        let physics_props = PhysicsProperties {
            is_movable: true,
            affected_by_gravity: true,
            has_collision: true,
            ..Default::default()
        };

        let entity_id = scene
            .create_physical_entity("falling_entity", (0.0, 10.0, 0.0), physics_props)
            .unwrap();

        // Get initial position
        let initial_y = scene.get_entity(entity_id).unwrap().get_y();
        assert_eq!(initial_y, 10.0, "Entity should spawn at the requested y");

        // Add entity to physics engine
        physics_engine.add_entity(scene.get_entity(entity_id).unwrap());

        // Run simulation for more steps to ensure visible movement
        for _ in 0..120 {
            // Increased from 60 to 120 steps
            physics_engine.step(&mut scene);
        }

        // Get final position and check with a reasonable threshold.
        // The engine uses screen-space coordinates: +Y points down, so a
        // falling entity's y must increase.
        let final_y = scene.get_entity(entity_id).unwrap().get_y();
        assert!(
            final_y > initial_y + 1.0, // Ensure significant movement
            "Entity should have fallen due to gravity (+Y is down). Initial Y: {}, Final Y: {}",
            initial_y,
            final_y
        );
    }

    #[test]
    fn test_collision_detection() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics_engine = PhysicsEngine::new();

        // Create ground below the falling object (screen space: +Y is down)
        let ground_props = PhysicsProperties {
            is_movable: false,
            affected_by_gravity: false,
            has_collision: true,
            ..Default::default()
        };

        let ground_id = scene
            .create_physical_entity("ground", (0.0, 10.0, 0.0), ground_props)
            .unwrap();

        // Create falling object above the ground
        let falling_props = PhysicsProperties {
            is_movable: true,
            affected_by_gravity: true,
            has_collision: true,
            ..Default::default()
        };

        let falling_id = scene
            .create_physical_entity("falling_object", (0.0, 0.0, 0.0), falling_props)
            .unwrap();

        // Add entities to physics engine
        physics_engine.add_entity(scene.get_entity(ground_id).unwrap());
        physics_engine.add_entity(scene.get_entity(falling_id).unwrap());

        // Run simulation and check for collisions
        let mut collision_detected = false;
        for _ in 0..60 {
            physics_engine.step(&mut scene);
            let colliding = physics_engine.get_colliding_entities(falling_id);
            if colliding.contains(&ground_id) {
                collision_detected = true;
                break;
            }
        }

        assert!(collision_detected, "Collision should have been detected");
    }

    #[test]
    fn test_cleanup() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics_engine = PhysicsEngine::new();

        // Create and add entity
        let physics_props = PhysicsProperties::default();
        let entity_id = scene
            .create_physical_entity("test_entity", (0.0, 0.0, 0.0), physics_props)
            .unwrap();

        physics_engine.add_entity(scene.get_entity(entity_id).unwrap());

        // Verify entity is added
        assert!(!physics_engine.is_empty());

        // Cleanup
        physics_engine.cleanup();

        // Verify everything is cleared
        assert!(physics_engine.is_empty());
    }

    #[test]
    fn test_re_adding_entity_does_not_leak_bodies() {
        // Regression test: re-loading a scene (e.g. play -> pause -> resume)
        // must not create duplicate rigid bodies for the same entity.
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics_engine = PhysicsEngine::new();

        let physics_props = PhysicsProperties {
            is_movable: true,
            affected_by_gravity: true,
            has_collision: true,
            ..Default::default()
        };

        let entity_id = scene
            .create_physical_entity("test_entity", (3.0, 4.0, 0.0), physics_props)
            .unwrap();

        physics_engine.load_scene(&scene);
        assert_eq!(physics_engine.rigid_body_count(), 1);

        // Re-load the same scene twice more
        physics_engine.load_scene(&scene);
        physics_engine.load_scene(&scene);

        assert_eq!(
            physics_engine.rigid_body_count(),
            1,
            "Re-loading a scene must replace bodies, not duplicate them"
        );
        assert!(physics_engine.has_rigid_body(entity_id));
    }

    #[test]
    fn test_spawn_position_uses_xy_attributes() {
        // Regression test: entities created via create_physical_entity store
        // x/y float attributes; the physics engine must spawn bodies there
        // instead of defaulting to the origin.
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics_engine = PhysicsEngine::new();

        let physics_props = PhysicsProperties {
            // dynamic without gravity: the step writes the body position back
            is_movable: true,
            affected_by_gravity: false,
            has_collision: true,
            ..Default::default()
        };

        let entity_id = scene
            .create_physical_entity("anchored_entity", (25.0, -7.5, 0.0), physics_props)
            .unwrap();

        physics_engine.add_entity(scene.get_entity(entity_id).unwrap());

        // Step once; x/y must reflect the spawn position
        physics_engine.step(&mut scene);

        let entity = scene.get_entity(entity_id).unwrap();
        assert_eq!(entity.get_x(), 25.0, "Body should spawn at the entity's x");
        assert_eq!(entity.get_y(), -7.5, "Body should spawn at the entity's y");
    }

    #[test]
    fn test_gravity_scale_attribute() {
        // Two identical falling entities; one with gravity_scale = 3 must
        // fall noticeably farther in the same time.
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics_engine = PhysicsEngine::new();

        let props = PhysicsProperties {
            is_movable: true,
            affected_by_gravity: true,
            // Colliders give the bodies mass; without mass gravity can't act
            has_collision: true,
            ..Default::default()
        };

        let normal_id = scene
            .create_physical_entity("normal", (0.0, 0.0, 0.0), props.clone())
            .unwrap();
        let heavy_id = scene
            .create_physical_entity("heavy", (100.0, 0.0, 0.0), props)
            .unwrap();
        scene
            .get_entity_mut(heavy_id)
            .unwrap()
            .create_attribute(
                "gravity_scale",
                rust_2d_game_engine::scene::AttributeType::Float,
                rust_2d_game_engine::scene::AttributeValue::Float(3.0),
            )
            .unwrap();

        physics_engine.add_entity(scene.get_entity(normal_id).unwrap());
        physics_engine.add_entity(scene.get_entity(heavy_id).unwrap());

        for _ in 0..60 {
            physics_engine.step(&mut scene);
        }

        let normal_y = scene.get_entity(normal_id).unwrap().get_y();
        let heavy_y = scene.get_entity(heavy_id).unwrap().get_y();
        assert!(
            heavy_y > normal_y * 2.0,
            "gravity_scale=3 should fall much faster: normal_y={}, heavy_y={}",
            normal_y,
            heavy_y
        );
    }

    #[test]
    fn test_resting_bodies_stay_simulated() {
        // A stack resting on the floor must settle, keep its contacts, and
        // still respond to scripts afterwards.
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let floor = sized_entity(&mut scene, "floor", (0.0, 100.0), (400.0, 20.0), fixed());
        let lower = sized_entity(
            &mut scene,
            "lower",
            (90.0, 75.0),
            (20.0, 20.0),
            dynamic(true),
        );
        let upper = sized_entity(
            &mut scene,
            "upper",
            (90.0, 50.0),
            (20.0, 20.0),
            dynamic(true),
        );
        physics.load_scene(&scene);

        for _ in 0..300 {
            physics.step(&mut scene);
        }
        let lower_y = scene.get_entity(lower).unwrap().get_y();
        let upper_y = scene.get_entity(upper).unwrap().get_y();
        assert!(
            (lower_y - 80.0).abs() < 0.5,
            "lower box rests on the floor: {}",
            lower_y
        );
        assert!(
            (upper_y - 60.0).abs() < 0.5,
            "upper box rests on the lower: {}",
            upper_y
        );
        assert!(physics.get_colliding_entities(lower).contains(&floor));

        physics.set_velocity(lower, (100.0, 0.0));
        for _ in 0..10 {
            physics.step(&mut scene);
        }
        assert!(
            scene.get_entity(lower).unwrap().get_x() > 95.0,
            "a resting body must still respond to set_velocity"
        );
    }

    #[test]
    fn test_rotation_is_written_back_around_the_center() {
        // A spinning body reports its angle through the `rotation`
        // attribute; it rotates around the sprite center, so the top-left
        // corner of the unrotated sprite (x/y) stays put.
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let props = PhysicsProperties {
            can_rotate: true,
            ..dynamic(false)
        };
        let id = sized_entity(&mut scene, "spinner", (40.0, 60.0), (30.0, 10.0), props);
        physics.add_entity(scene.get_entity(id).unwrap());

        physics.set_angular_velocity(id, std::f32::consts::FRAC_PI_2);
        for _ in 0..30 {
            physics.step(&mut scene);
        }

        let rotation = float_attr(&scene, id, "rotation").expect("rotation attribute");
        assert!(
            (rotation - 45.0).abs() < 1.0,
            "half a second at 90°/s: {}",
            rotation
        );
        let entity = scene.get_entity(id).unwrap();
        assert!((entity.get_x() - 40.0).abs() < 1e-3);
        assert!((entity.get_y() - 60.0).abs() < 1e-3);

        let outline = physics.collider_outlines()[0];
        assert_eq!(
            outline.center,
            (55.0, 65.0),
            "collider centered on the sprite"
        );
        assert!((outline.rotation.to_degrees() - rotation).abs() < 1e-3);
    }

    #[test]
    fn test_apply_force_is_frame_rate_independent() {
        // The same force applied every frame must produce the same motion
        // at 30, 60 and 144 frames per second.
        let velocity_after_one_second = |frame_dt: f32| {
            let mut scene = Scene::new("test_scene").unwrap();
            let mut physics = PhysicsEngine::new();
            let id = sized_entity(&mut scene, "ship", (0.0, 0.0), (10.0, 10.0), dynamic(false));
            physics.add_entity(scene.get_entity(id).unwrap());
            simulate_frames(&mut physics, &mut scene, frame_dt, 1.0, |physics| {
                physics.apply_force(id, (1000.0, 0.0))
            });
            physics.get_velocity(id).unwrap().0
        };

        let at_60 = velocity_after_one_second(1.0 / 60.0);
        for frame_dt in [1.0 / 30.0, 1.0 / 144.0] {
            let other = velocity_after_one_second(frame_dt);
            assert!(
                (other - at_60).abs() / at_60 < 0.05,
                "frame_dt {}: {} vs {} at 60 fps",
                frame_dt,
                other,
                at_60
            );
        }
    }

    #[test]
    fn test_torque_does_not_accumulate() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let props = PhysicsProperties {
            can_rotate: true,
            ..dynamic(false)
        };
        let id = sized_entity(&mut scene, "wheel", (0.0, 0.0), (20.0, 20.0), props);
        physics.add_entity(scene.get_entity(id).unwrap());

        // One frame of torque, then nothing
        physics.apply_torque(id, 5_000_000.0);
        physics.step(&mut scene);
        let spin = physics.get_angular_velocity(id).unwrap();
        assert!(spin > 0.0);
        for _ in 0..30 {
            physics.step(&mut scene);
        }
        let later = physics.get_angular_velocity(id).unwrap();
        assert!(
            (later - spin).abs() < 1e-3,
            "spin must not keep growing: {} -> {}",
            spin,
            later
        );
    }

    #[test]
    fn test_cleanup_restores_default_gravity() {
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, -500.0);
        physics.cleanup();
        assert_eq!(physics.get_gravity(), DEFAULT_GRAVITY);
    }

    #[test]
    fn test_bodies_of_removed_entities_are_dropped() {
        // An entity deleted from the scene without telling the physics
        // engine must not stay behind as an invisible obstacle, nor break
        // the other entities' updates.
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let ghost = sized_entity(&mut scene, "ghost", (0.0, 0.0), (10.0, 10.0), dynamic(true));
        let other = sized_entity(
            &mut scene,
            "other",
            (50.0, 0.0),
            (10.0, 10.0),
            dynamic(true),
        );
        physics.load_scene(&scene);

        scene.delete_entity(ghost).unwrap();
        for _ in 0..30 {
            physics.step(&mut scene);
        }

        assert!(!physics.has_rigid_body(ghost));
        assert_eq!(physics.rigid_body_count(), 1);
        assert!(
            scene.get_entity(other).unwrap().get_y() > 0.0,
            "others keep moving"
        );
    }

    #[test]
    fn test_set_position_teleports_body() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let id = sized_entity(
            &mut scene,
            "player",
            (0.0, 0.0),
            (10.0, 10.0),
            dynamic(false),
        );
        physics.add_entity(scene.get_entity(id).unwrap());

        physics.set_position(id, 200.0, 150.0);
        physics.step(&mut scene);

        let entity = scene.get_entity(id).unwrap();
        assert_eq!((entity.get_x(), entity.get_y()), (200.0, 150.0));
    }

    #[test]
    fn test_gravity_field_attracts_bodies() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 0.0);
        let planet_props = PhysicsProperties {
            creates_gravity: true,
            ..fixed()
        };
        sized_entity(
            &mut scene,
            "planet",
            (-10.0, -10.0),
            (20.0, 20.0),
            planet_props,
        );
        let moon = sized_entity(
            &mut scene,
            "moon",
            (95.0, -5.0),
            (10.0, 10.0),
            dynamic(true),
        );
        physics.load_scene(&scene);

        for _ in 0..60 {
            physics.step(&mut scene);
        }

        // 50 px/s² at 100 px: about 25 px in one second
        let moved = 95.0 - scene.get_entity(moon).unwrap().get_x();
        assert!(
            moved > 15.0 && moved < 40.0,
            "moon moved {} px towards the planet",
            moved
        );
    }

    #[test]
    fn test_body_without_collider_still_falls() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let props = PhysicsProperties {
            has_collision: false,
            ..dynamic(true)
        };
        let id = scene
            .create_physical_entity("ghost", (0.0, 0.0, 0.0), props)
            .unwrap();
        physics.add_entity(scene.get_entity(id).unwrap());
        assert!(!physics.has_collider(id));

        for _ in 0..60 {
            physics.step(&mut scene);
        }
        assert!(scene.get_entity(id).unwrap().get_y() > 10.0);
    }

    #[test]
    fn test_collider_shape_defaults_to_rectangle() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let square = sized_entity(&mut scene, "crate", (0.0, 0.0), (32.0, 32.0), fixed());
        let ball = sized_entity(&mut scene, "ball", (100.0, 0.0), (40.0, 20.0), fixed());
        scene
            .get_entity_mut(ball)
            .unwrap()
            .create_attribute(
                "collider_shape",
                AttributeType::String,
                AttributeValue::String("circle".to_string()),
            )
            .unwrap();
        physics.add_entity(scene.get_entity(square).unwrap());
        physics.add_entity(scene.get_entity(ball).unwrap());

        let mut outlines = physics.collider_outlines();
        outlines.sort_by(|a, b| a.center.0.total_cmp(&b.center.0));
        assert_eq!(outlines[0].shape, ColliderShape::Rectangle);
        assert_eq!(outlines[0].size, (32.0, 32.0));
        assert_eq!(outlines[1].shape, ColliderShape::Circle);
        assert_eq!(
            outlines[1].size,
            (20.0, 20.0),
            "circles fit inside the body"
        );
    }

    #[test]
    fn test_sprite_sheet_bodies_are_one_frame_big() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        // 64 x 32 pixels: 4 x 2 frames of 16 x 16
        let sheet = tempfile::Builder::new()
            .prefix("rust2d_sheet_")
            .suffix(".png")
            .tempfile()
            .unwrap()
            .into_temp_path();
        image::RgbaImage::new(64, 32).save(&sheet).unwrap();
        let id = scene
            .create_physical_entity("runner", (0.0, 0.0, 0.0), fixed())
            .unwrap();
        let entity = scene.get_entity_mut(id).unwrap();
        entity.add_image(sheet.to_path_buf()).unwrap();
        entity
            .set_or_create_attribute("frame_size", AttributeValue::Vector2(16.0, 16.0))
            .unwrap();
        physics.add_entity(scene.get_entity(id).unwrap());

        assert_eq!(physics.collider_outlines()[0].size, (16.0, 16.0));
    }

    fn set_attribute(scene: &mut Scene, id: Uuid, name: &str, value: AttributeValue) {
        scene
            .get_entity_mut(id)
            .unwrap()
            .set_or_create_attribute(name, value)
            .unwrap();
    }

    fn y(scene: &Scene, id: Uuid) -> f32 {
        scene.get_entity(id).unwrap().get_y()
    }

    #[test]
    fn test_sensors_detect_overlaps_without_blocking() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        // A trigger zone across the path of a falling box
        let zone = sized_entity(&mut scene, "zone", (0.0, 50.0), (100.0, 20.0), fixed());
        set_attribute(&mut scene, zone, "is_sensor", AttributeValue::Boolean(true));
        let falling = sized_entity(&mut scene, "box", (40.0, 0.0), (10.0, 10.0), dynamic(true));
        physics.load_scene(&scene);
        // Debug outlines tell trigger zones apart
        let sensor_sizes: Vec<(f32, f32)> = physics
            .collider_outlines()
            .iter()
            .filter(|outline| outline.is_sensor)
            .map(|outline| outline.size)
            .collect();
        assert_eq!(sensor_sizes, vec![(100.0, 20.0)]);

        let mut overlapped = false;
        for _ in 0..240 {
            physics.step(&mut scene);
            if physics.get_colliding_entities(falling).contains(&zone) {
                overlapped = true;
                assert!(
                    physics.get_colliding_entities(zone).contains(&falling),
                    "both sides see the overlap"
                );
            }
        }
        assert!(overlapped, "the box passed through the zone");
        assert!(y(&scene, falling) > 100.0, "sensors don't block");
    }

    #[test]
    fn test_dynamic_sensors_still_fall() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let coin = sized_entity(&mut scene, "coin", (0.0, 0.0), (10.0, 10.0), dynamic(true));
        set_attribute(&mut scene, coin, "is_sensor", AttributeValue::Boolean(true));
        physics.load_scene(&scene);
        for _ in 0..60 {
            physics.step(&mut scene);
        }
        assert!(y(&scene, coin) > 10.0, "y = {}", y(&scene, coin));
    }

    #[test]
    fn test_collision_layers_filter_contacts() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let floor = sized_entity(&mut scene, "floor", (0.0, 100.0), (200.0, 20.0), fixed());
        // On layer 2 and colliding only with layer 2: falls through the floor
        let ghost = sized_entity(
            &mut scene,
            "ghost",
            (20.0, 50.0),
            (10.0, 10.0),
            dynamic(true),
        );
        set_attribute(
            &mut scene,
            ghost,
            "collision_layer",
            AttributeValue::Integer(2),
        );
        set_attribute(
            &mut scene,
            ghost,
            "collides_with",
            AttributeValue::String("2".to_string()),
        );
        let solid = sized_entity(
            &mut scene,
            "solid",
            (60.0, 50.0),
            (10.0, 10.0),
            dynamic(true),
        );
        // Invalid values fall back to the defaults: layer 1, every layer
        let odd = sized_entity(
            &mut scene,
            "odd",
            (100.0, 50.0),
            (10.0, 10.0),
            dynamic(true),
        );
        set_attribute(
            &mut scene,
            odd,
            "collision_layer",
            AttributeValue::Integer(40),
        );
        set_attribute(
            &mut scene,
            odd,
            "collides_with",
            AttributeValue::String("enemies".to_string()),
        );
        physics.load_scene(&scene);

        for _ in 0..300 {
            physics.step(&mut scene);
        }
        assert!(y(&scene, ghost) > 150.0, "y = {}", y(&scene, ghost));
        assert!(!physics.get_colliding_entities(ghost).contains(&floor));
        for id in [solid, odd] {
            assert!((y(&scene, id) - 90.0).abs() < 1.0, "y = {}", y(&scene, id));
            assert!(physics.get_colliding_entities(id).contains(&floor));
        }
    }

    #[test]
    fn test_raycast() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let floor = sized_entity(&mut scene, "floor", (0.0, 100.0), (200.0, 20.0), fixed());
        let zone = sized_entity(&mut scene, "zone", (0.0, 40.0), (200.0, 20.0), fixed());
        set_attribute(&mut scene, zone, "is_sensor", AttributeValue::Boolean(true));
        let player = sized_entity(&mut scene, "player", (45.0, 0.0), (10.0, 10.0), fixed());
        physics.load_scene(&scene);
        // Queries see the colliders that existed at the last step
        physics.step(&mut scene);

        // Down from the player's center: through the sensor, onto the floor
        let hit = physics
            .raycast((50.0, 5.0), (50.0, 500.0), Some(player))
            .unwrap();
        assert_eq!(hit.entity_id, floor);
        assert!((hit.point.0 - 50.0).abs() < 0.01 && (hit.point.1 - 100.0).abs() < 0.01);
        assert!((hit.distance - 95.0).abs() < 0.01);

        // Without excluding the player, the ray starts inside it
        let hit = physics.raycast((50.0, 5.0), (50.0, 500.0), None).unwrap();
        assert_eq!(hit.entity_id, player);

        // Too short, pointing away, or no length at all: no hit
        assert!(
            physics
                .raycast((50.0, 5.0), (50.0, 90.0), Some(player))
                .is_none()
        );
        assert!(
            physics
                .raycast((50.0, 5.0), (50.0, -100.0), Some(player))
                .is_none()
        );
        assert!(physics.raycast((1.0, 1.0), (1.0, 1.0), None).is_none());
    }

    /// A tilemap entity at `position` with 16 x 16 tiles in `cells`.
    fn tilemap(
        scene: &mut Scene,
        position: (f32, f32),
        cells: &[(i32, i32)],
        collision: bool,
    ) -> Uuid {
        let id = scene
            .create_physical_entity(
                "ground",
                (position.0, position.1, 0.0),
                PhysicsProperties {
                    has_collision: collision,
                    ..Default::default()
                },
            )
            .unwrap();
        let mut map = rust_2d_game_engine::scene::Tilemap::new("tiles.png".into(), (16, 16));
        for (column, row) in cells {
            map.set(*column, *row, Some(0)).unwrap();
        }
        scene.get_entity_mut(id).unwrap().tilemap = Some(Box::new(map));
        id
    }

    fn row_of_tiles(columns: i32) -> Vec<(i32, i32)> {
        (0..columns).map(|column| (column, 0)).collect()
    }

    #[test]
    fn test_tilemaps_at_the_coordinate_limits_collide() {
        use rust_2d_game_engine::scene::MAX_TILEMAP_COORDINATE as MAX;

        // Voxel coordinates don't overflow at the limits
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let far = tilemap(&mut scene, (0.0, 0.0), &[(MAX, MAX), (MAX - 1, MAX)], true);
        let near = tilemap(
            &mut scene,
            (0.0, 0.0),
            &[(-MAX, -MAX), (1 - MAX, -MAX)],
            true,
        );
        physics.load_scene(&scene);
        for _ in 0..3 {
            physics.step(&mut scene);
        }
        assert!(physics.has_collider(far) && physics.has_collider(near));
    }

    #[test]
    fn test_bodies_land_on_tilemaps() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let ground = tilemap(&mut scene, (0.0, 100.0), &row_of_tiles(20), true);
        let falling = sized_entity(&mut scene, "box", (50.0, 0.0), (10.0, 10.0), dynamic(true));
        physics.load_scene(&scene);
        for _ in 0..240 {
            physics.step(&mut scene);
        }
        assert!(
            (y(&scene, falling) - 90.0).abs() < 1.0,
            "y = {}",
            y(&scene, falling)
        );
        assert!(physics.get_colliding_entities(falling).contains(&ground));

        // One outline per tile, centered on it
        let outlines = physics.collider_outlines();
        let tiles: Vec<(f32, f32)> = outlines
            .iter()
            .filter(|outline| outline.size == (16.0, 16.0))
            .map(|outline| outline.center)
            .collect();
        assert_eq!(tiles.len(), 20);
        assert!(tiles.contains(&(8.0, 108.0)) && tiles.contains(&(312.0, 108.0)));

        // Raycasts hit it
        let hit = physics.raycast((5.0, 0.0), (5.0, 500.0), None).unwrap();
        assert_eq!(hit.entity_id, ground);
        assert!((hit.point.1 - 100.0).abs() < 0.01);
    }

    #[test]
    fn test_sliding_along_tiles_doesnt_catch_on_their_edges() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 200.0);
        let ground = tilemap(&mut scene, (0.0, 100.0), &row_of_tiles(60), true);
        let slider = sized_entity(&mut scene, "box", (10.0, 84.0), (16.0, 16.0), dynamic(true));
        // Frictionless: only catching on an edge could slow it down
        for id in [ground, slider] {
            set_attribute(&mut scene, id, "friction", AttributeValue::Float(0.0));
        }
        physics.load_scene(&scene);
        // Settle, then slide right across many tile edges
        for _ in 0..30 {
            physics.step(&mut scene);
        }
        physics.set_velocity(slider, (200.0, 0.0));
        let start_x = scene.get_entity(slider).unwrap().get_x();
        let mut lowest_speed = f32::MAX;
        for _ in 0..120 {
            physics.step(&mut scene);
            lowest_speed = lowest_speed.min(physics.get_velocity(slider).unwrap().0);
        }
        let travelled = scene.get_entity(slider).unwrap().get_x() - start_x;
        assert!(travelled > 380.0, "slowed down: {} px in 2 s", travelled);
        assert!(
            lowest_speed > 190.0,
            "caught on an edge: speed {}",
            lowest_speed
        );
        assert!(
            (y(&scene, slider) - 84.0).abs() < 1.0,
            "y = {}",
            y(&scene, slider)
        );
    }

    #[test]
    fn test_removing_tiles_drops_what_rests_on_them() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let ground = tilemap(&mut scene, (0.0, 100.0), &row_of_tiles(10), true);
        let resting = sized_entity(&mut scene, "box", (40.0, 80.0), (10.0, 10.0), dynamic(true));
        physics.load_scene(&scene);
        // Long enough for the box to fall asleep
        for _ in 0..600 {
            physics.step(&mut scene);
        }
        let rest_y = y(&scene, resting);

        let entity = scene.get_entity_mut(ground).unwrap();
        let map = entity.tilemap.as_mut().unwrap();
        for column in 1..5 {
            map.set(column, 0, None).unwrap();
        }
        physics.update_tilemap(scene.get_entity(ground).unwrap());
        for _ in 0..60 {
            physics.step(&mut scene);
        }
        assert!(y(&scene, resting) > rest_y + 20.0, "fell through the gap");
    }

    /// Change tiles of a tilemap with `change`, and its colliders cell by
    /// cell.
    fn change_tiles(
        scene: &mut Scene,
        physics: &mut PhysicsEngine,
        map_id: Uuid,
        change: impl FnOnce(&mut rust_2d_game_engine::scene::Tilemap) -> Vec<(i32, i32)>,
    ) {
        let entity = scene.get_entity_mut(map_id).unwrap();
        let changed = change(entity.tilemap.as_mut().unwrap());
        physics.update_tilemap_cells(scene.get_entity(map_id).unwrap(), &changed);
    }

    #[test]
    fn test_tiles_changed_cell_by_cell_collide_as_they_are() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 200.0);
        let ground = tilemap(&mut scene, (0.0, 100.0), &row_of_tiles(60), true);
        // Frictionless: only catching on an edge could slow the slider below
        set_attribute(&mut scene, ground, "friction", AttributeValue::Float(0.0));
        let resting = sized_entity(&mut scene, "box", (40.0, 80.0), (10.0, 10.0), dynamic(true));
        physics.load_scene(&scene);
        for _ in 0..600 {
            physics.step(&mut scene);
        }
        let rest_y = y(&scene, resting);

        // A tile taken out and put back in the middle of the row: still
        // smooth to slide along
        change_tiles(&mut scene, &mut physics, ground, |map| {
            map.fill_rect((30, 30), (0, 0), None).unwrap()
        });
        change_tiles(&mut scene, &mut physics, ground, |map| {
            map.fill_rect((30, 30), (0, 0), Some(0)).unwrap()
        });
        let slider = sized_entity(
            &mut scene,
            "slider",
            (420.0, 84.0),
            (16.0, 16.0),
            dynamic(true),
        );
        set_attribute(&mut scene, slider, "friction", AttributeValue::Float(0.0));
        physics.add_entity(scene.get_entity(slider).unwrap());
        for _ in 0..30 {
            physics.step(&mut scene);
        }
        physics.set_velocity(slider, (200.0, 0.0));
        let mut lowest_speed = f32::MAX;
        for _ in 0..60 {
            physics.step(&mut scene);
            lowest_speed = lowest_speed.min(physics.get_velocity(slider).unwrap().0);
        }
        assert!(lowest_speed > 190.0, "caught on an edge: {}", lowest_speed);

        // Taken out under the sleeping box: it falls into the gap, onto a
        // tile put in where there was none
        change_tiles(&mut scene, &mut physics, ground, |map| {
            let mut changed = map.fill_rect((1, 4), (0, 0), None).unwrap();
            changed.extend(map.fill_rect((2, 2), (3, 3), Some(0)).unwrap());
            changed
        });
        for _ in 0..120 {
            physics.step(&mut scene);
        }
        let landed = y(&scene, resting);
        assert!(landed > rest_y + 20.0, "fell: y = {}", landed);
        assert!(
            (landed - (100.0 + 48.0 - 10.0)).abs() < 1.0,
            "on the new tile: y = {}",
            landed
        );

        // Every solid tile gone: no collider left; one back: there's one again
        change_tiles(&mut scene, &mut physics, ground, |map| {
            map.fill_rect((0, 59), (0, 3), None).unwrap()
        });
        assert!(!physics.has_collider(ground));
        change_tiles(&mut scene, &mut physics, ground, |map| {
            map.fill_rect((0, 0), (5, 5), Some(0)).unwrap()
        });
        assert!(physics.has_collider(ground));

        // A one-way tile where the map had none: its colliders are rebuilt
        // with one; taken out again, that one goes
        change_tiles(&mut scene, &mut physics, ground, |map| {
            map.set_tile_collision(1, rust_2d_game_engine::scene::TileCollision::OneWay);
            map.fill_rect((10, 10), (5, 5), Some(1)).unwrap()
        });
        let one_way = |physics: &PhysicsEngine| {
            physics
                .collider_outlines()
                .iter()
                .filter(|outline| outline.one_way)
                .count()
        };
        assert_eq!(one_way(&physics), 1);
        change_tiles(&mut scene, &mut physics, ground, |map| {
            map.fill_rect((10, 10), (5, 5), None).unwrap()
        });
        assert_eq!(one_way(&physics), 0);
        assert!(physics.has_collider(ground), "the solid tile stays");
    }

    #[test]
    fn test_tilemaps_without_collision_let_bodies_through() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        tilemap(&mut scene, (0.0, 100.0), &row_of_tiles(20), false);
        let falling = sized_entity(&mut scene, "box", (50.0, 0.0), (10.0, 10.0), dynamic(true));
        physics.load_scene(&scene);
        for _ in 0..240 {
            physics.step(&mut scene);
        }
        assert!(y(&scene, falling) > 150.0, "y = {}", y(&scene, falling));
    }

    /// Make tile 0, which the cells of [`tilemap`] have, collide as `kind`.
    fn set_tile_kind(scene: &mut Scene, id: Uuid, kind: TileCollision) {
        let entity = scene.get_entity_mut(id).unwrap();
        entity.tilemap.as_mut().unwrap().set_tile_collision(0, kind);
    }

    #[test]
    fn test_one_way_tiles_hold_bodies_coming_from_above_only() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 400.0);
        // A platform from y = 100 to 116
        let platform = tilemap(&mut scene, (0.0, 100.0), &row_of_tiles(20), true);
        set_tile_kind(&mut scene, platform, TileCollision::OneWay);
        let lander = sized_entity(
            &mut scene,
            "lander",
            (40.0, 0.0),
            (10.0, 10.0),
            dynamic(true),
        );
        let jumper = sized_entity(
            &mut scene,
            "jumper",
            (200.0, 130.0),
            (10.0, 10.0),
            dynamic(true),
        );
        physics.load_scene(&scene);
        // From below the platform, up through it
        physics.set_velocity(jumper, (0.0, -300.0));

        let mut highest = f32::MAX;
        for _ in 0..240 {
            physics.step(&mut scene);
            highest = highest.min(y(&scene, jumper));
            // (Resting bodies jitter around 0)
            let rising = physics.get_velocity(jumper).unwrap().1 < -1.0;
            assert!(
                !(rising && physics.get_colliding_entities(jumper).contains(&platform)),
                "touched the platform on the way up at y = {}",
                y(&scene, jumper)
            );
        }
        assert!(
            highest < 50.0,
            "blocked from below: rose to y = {}",
            highest
        );
        // Both rest on top of it
        for id in [lander, jumper] {
            assert!((y(&scene, id) - 90.0).abs() < 1.0, "y = {}", y(&scene, id));
            assert!(physics.get_colliding_entities(id).contains(&platform));
        }
    }

    #[test]
    fn test_bodies_move_through_one_way_tiles_sideways() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 0.0);
        // A column of one-way tiles from x = 100 to 116
        let wall = tilemap(&mut scene, (100.0, 100.0), &[(0, 0), (0, 1), (0, 2)], true);
        set_tile_kind(&mut scene, wall, TileCollision::OneWay);
        let mover = sized_entity(
            &mut scene,
            "mover",
            (40.0, 115.0),
            (10.0, 10.0),
            dynamic(false),
        );
        physics.load_scene(&scene);
        physics.set_velocity(mover, (200.0, 0.0));
        for _ in 0..60 {
            physics.step(&mut scene);
        }
        let x = scene.get_entity(mover).unwrap().get_x();
        assert!(x > 230.0, "stopped at x = {}", x);
    }

    #[test]
    fn test_passable_tiles_dont_collide() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        // Passable tiles (1) at y = 100, solid ones (0) at y = 148, one-way
        // ones (2) beside them
        let mut map = rust_2d_game_engine::scene::Tilemap::new("tiles.png".into(), (16, 16));
        for column in 0..10 {
            map.set(column, 0, Some(1)).unwrap();
            map.set(column, 3, Some(0)).unwrap();
            map.set(column + 10, 3, Some(2)).unwrap();
        }
        map.set_tile_collision(1, TileCollision::Passable);
        map.set_tile_collision(2, TileCollision::OneWay);
        let ground = scene
            .create_physical_entity("ground", (0.0, 100.0, 0.0), PhysicsProperties::default())
            .unwrap();
        scene.get_entity_mut(ground).unwrap().tilemap = Some(Box::new(map));
        let falling = sized_entity(&mut scene, "box", (50.0, 0.0), (10.0, 10.0), dynamic(true));
        physics.load_scene(&scene);
        for _ in 0..300 {
            physics.step(&mut scene);
        }
        assert!(
            (y(&scene, falling) - 138.0).abs() < 1.0,
            "y = {}",
            y(&scene, falling)
        );

        // Outlines: the solid tiles, and the one-way tiles' top edges
        let outlines = physics.collider_outlines();
        let one_way = outlines.iter().filter(|outline| outline.one_way).count();
        assert_eq!(
            (outlines.len() - one_way, one_way),
            (10 + 1, 10),
            "box, then tiles"
        );

        // Turning the solid tiles passable drops the box
        let entity = scene.get_entity_mut(ground).unwrap();
        entity
            .tilemap
            .as_mut()
            .unwrap()
            .set_tile_collision(0, TileCollision::Passable);
        physics.update_tilemap(scene.get_entity(ground).unwrap());
        for _ in 0..60 {
            physics.step(&mut scene);
        }
        assert!(y(&scene, falling) > 150.0, "y = {}", y(&scene, falling));
    }

    #[test]
    fn test_bodies_drop_through_one_way_tiles_on_request() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 400.0);
        // A platform at y = 100 over solid ground at y = 300
        let platform = tilemap(&mut scene, (0.0, 100.0), &row_of_tiles(10), true);
        set_tile_kind(&mut scene, platform, TileCollision::OneWay);
        tilemap(&mut scene, (0.0, 300.0), &row_of_tiles(10), true);
        let body = sized_entity(&mut scene, "box", (40.0, 80.0), (10.0, 10.0), dynamic(true));
        physics.load_scene(&scene);
        // Long enough to fall asleep on the platform
        for _ in 0..600 {
            physics.step(&mut scene);
        }
        assert!(
            (y(&scene, body) - 90.0).abs() < 1.0,
            "y = {}",
            y(&scene, body)
        );

        assert!(physics.drop_through_platforms(body));
        let mut touched = false;
        for _ in 0..120 {
            physics.step(&mut scene);
            touched |= physics.get_colliding_entities(body).contains(&platform);
        }
        assert!(
            (y(&scene, body) - 290.0).abs() < 1.0,
            "on the ground: y = {}",
            y(&scene, body)
        );
        assert!(!touched, "falling through isn't colliding");

        // The platform holds it again: jumping up, it lands back on top
        physics.set_velocity(body, (0.0, -420.0));
        for _ in 0..180 {
            physics.step(&mut scene);
        }
        assert!(
            (y(&scene, body) - 90.0).abs() < 1.0,
            "y = {}",
            y(&scene, body)
        );
    }

    #[test]
    fn test_solid_tiles_cant_be_dropped_through() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 400.0);
        tilemap(&mut scene, (0.0, 100.0), &row_of_tiles(10), true);
        let body = sized_entity(&mut scene, "box", (40.0, 80.0), (10.0, 10.0), dynamic(true));
        physics.load_scene(&scene);
        for _ in 0..60 {
            physics.step(&mut scene);
        }
        assert!(!physics.drop_through_platforms(body), "on solid ground");
        for _ in 0..60 {
            physics.step(&mut scene);
        }
        assert!(
            (y(&scene, body) - 90.0).abs() < 1.0,
            "y = {}",
            y(&scene, body)
        );
        assert!(
            !physics.drop_through_platforms(uuid::Uuid::new_v4()),
            "no body"
        );
    }

    /// How many tiles `hill`'s ground has.
    const HILL_GROUND: usize = 94;

    /// A tilemap of 16 x 16 tiles: ground in row 6 (its top at y = 96) from
    /// column -30 to 63, and
    /// on it a hill two tiles high from column 10 to 16, 45° slopes up on
    /// its left (tile 1) and down on its right (tile 2), and from column 24
    /// to 30 a hill one tile high, with gentle slopes (tiles 3 to 6).
    fn hill(scene: &mut Scene) -> Uuid {
        let id = tilemap(scene, (0.0, 0.0), &row_of_tiles(0), true);
        let map = scene.get_entity_mut(id).unwrap().tilemap.as_mut().unwrap();
        map.set_tile_collision(1, TileCollision::SlopeUpRight);
        map.set_tile_collision(2, TileCollision::SlopeUpLeft);
        map.set_tile_collision(3, TileCollision::GentleUpRightLow);
        map.set_tile_collision(4, TileCollision::GentleUpRightHigh);
        map.set_tile_collision(5, TileCollision::GentleUpLeftHigh);
        map.set_tile_collision(6, TileCollision::GentleUpLeftLow);
        let mut put = |column, row, tile| map.set(column, row, Some(tile)).unwrap();
        for column in -30..64 {
            put(column, 6, 0);
        }
        for (column, tile) in [
            (24, 3),
            (25, 4),
            (26, 0),
            (27, 0),
            (28, 0),
            (29, 5),
            (30, 6),
        ] {
            put(column, 5, tile);
        }
        for column in 11..=15 {
            put(column, 5, 0);
        }
        put(10, 5, 1);
        put(11, 4, 1);
        put(12, 4, 0);
        put(13, 4, 0);
        put(14, 4, 2);
        put(16, 5, 2);
        id
    }

    /// The top of `hill`'s ground at x.
    fn hill_top(x: f32) -> f32 {
        match x {
            x if (160.0..176.0).contains(&x) => 96.0 - (x - 160.0),
            x if (176.0..192.0).contains(&x) => 80.0 - (x - 176.0),
            x if (192.0..224.0).contains(&x) => 64.0,
            x if (224.0..240.0).contains(&x) => 64.0 + (x - 224.0),
            x if (240.0..256.0).contains(&x) => 80.0,
            x if (256.0..272.0).contains(&x) => 80.0 + (x - 256.0),
            x if (384.0..416.0).contains(&x) => 96.0 - (x - 384.0) / 2.0,
            x if (416.0..464.0).contains(&x) => 80.0,
            x if (464.0..496.0).contains(&x) => 80.0 + (x - 464.0) / 2.0,
            _ => 96.0,
        }
    }

    /// How deep the bottom of a box at (x, y), 12 x 16 with corners
    /// rounded by `radius`, is in `hill`'s ground.
    fn depth_in_hill(x: f32, y: f32, radius: f32) -> f32 {
        let flat = (0..=24).map(|step| {
            (
                x + radius + (12.0 - 2.0 * radius) * step as f32 / 24.0,
                y + 16.0,
            )
        });
        let corners = (0..=12).flat_map(|step| {
            let angle = std::f32::consts::FRAC_PI_2 * step as f32 / 12.0;
            let (dx, dy) = (radius * angle.cos(), radius * angle.sin());
            let bottom = y + 16.0 - radius + dy;
            [(x + 12.0 - radius + dx, bottom), (x + radius - dx, bottom)]
        });
        flat.chain(corners)
            .map(|(px, py)| py - hill_top(px))
            .fold(f32::MIN, f32::max)
    }

    #[test]
    fn test_bodies_go_up_and_down_slopes_without_catching() {
        for (shape, speed) in [
            ("rectangle", 120.0_f32),
            ("rectangle", -120.0),
            ("rectangle", 240.0),
            ("rounded", 120.0),
            ("rounded", -120.0),
            ("rounded", 240.0),
        ] {
            let mut scene = Scene::new("test_scene").unwrap();
            let mut physics = PhysicsEngine::new();
            physics.set_gravity(0.0, 1500.0);
            let ground = hill(&mut scene);
            let start = if speed > 0.0 { 60.0 } else { 600.0 };
            let walker = sized_entity(
                &mut scene,
                "box",
                (start, 80.0),
                (12.0, 16.0),
                dynamic(true),
            );
            // Frictionless: only catching on an edge could stop it
            for id in [ground, walker] {
                set_attribute(&mut scene, id, "friction", AttributeValue::Float(0.0));
            }
            let text = AttributeValue::String(shape.to_string());
            set_attribute(&mut scene, walker, "collider_shape", text);
            let radius = if shape == "rounded" { 3.0 } else { 0.0 };
            physics.load_scene(&scene);
            // Walked as a player is: its speed set every frame, gravity kept.
            // Pushed sideways into a slope, it goes up it a little slower at
            // first; caught on an edge, it would stop.
            let mut trail = Vec::new();
            let mut sank: f32 = 0.0;
            for _ in 0..(60.0 * 6.0 * 120.0 / speed.abs()) as usize {
                let (_, vy) = physics.get_velocity(walker).unwrap();
                physics.set_velocity(walker, (speed, vy));
                physics.step(&mut scene);
                let (x, y) = {
                    let entity = scene.get_entity(walker).unwrap();
                    (entity.get_x(), entity.get_y())
                };
                trail.push(x);
                sank = sank.max(depth_in_hill(x, y, radius));
            }
            let case = format!("{} at {}", shape, speed);
            // The least it went in any 10 frames
            let slowest = trail
                .windows(10)
                .skip(5)
                .map(|frames| (frames[9] - frames[0]).abs())
                .fold(f32::MAX, f32::min);
            let x = scene.get_entity(walker).unwrap().get_x();
            if speed > 0.0 {
                assert!(x > 540.0, "{}: over the hills, x = {}", case, x);
            } else {
                assert!(x < 120.0, "{}: over the hills, x = {}", case, x);
            }
            assert!(
                slowest > speed.abs() / 60.0 * 10.0 * 0.5,
                "{}: caught, {} px in 10 frames",
                case,
                slowest
            );
            // Pushed sideways into the foot of a slope, it's in it by up to
            // three frames' way before it goes up (a rounded one, half
            // that): see physics.md's known limitations
            let frames = if shape == "rounded" { 1.5 } else { 3.0 };
            let most = speed.abs() / 60.0 * frames + 0.5;
            assert!(sank < most, "{}: {} px into the ground", case, sank);
            // ...and on the ground after the hill
            assert!(
                (y(&scene, walker) + 16.0 - 96.0).abs() < 0.5,
                "{}: y = {}",
                case,
                y(&scene, walker)
            );
        }
    }

    #[test]
    fn test_slopes_are_hit_by_rays_and_outlined() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        let ground = hill(&mut scene);
        physics.load_scene(&scene);
        physics.step(&mut scene);

        // A ray down onto the first slope: its normal points up and left
        let hit = physics.raycast((168.0, 0.0), (168.0, 200.0), None).unwrap();
        assert_eq!(hit.entity_id, ground);
        assert!((hit.point.1 - 88.0).abs() < 0.01, "{:?}", hit.point);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (hit.normal.0 + half).abs() < 1e-4 && (hit.normal.1 + half).abs() < 1e-4,
            "{:?}",
            hit.normal
        );
        let flat = physics.raycast((40.0, 0.0), (40.0, 200.0), None).unwrap();
        assert!((flat.point.1 - 96.0).abs() < 0.01);
        assert!(flat.normal.0.abs() < 1e-4 && (flat.normal.1 + 1.0).abs() < 1e-4);
        // From inside the ground: no surface, as with a map without slopes
        let inside = physics.raycast((40.0, 100.0), (40.0, 200.0), None).unwrap();
        assert_eq!((inside.distance, inside.normal), (0.0, (0.0, 0.0)));

        // One outline per tile: slopes as theirs
        let outlines = physics.collider_outlines();
        assert_eq!(outlines.len(), HILL_GROUND + 7 + 4 + 7);
        let slopes: Vec<((f32, f32), TileCollision)> = outlines
            .iter()
            .filter_map(|outline| match outline.shape {
                ColliderShape::Slope(kind) => Some((outline.center, kind)),
                _ => None,
            })
            .collect();
        assert_eq!(slopes.len(), 8);
        assert!(slopes.contains(&((168.0, 88.0), TileCollision::SlopeUpRight)));
        assert!(slopes.contains(&((392.0, 88.0), TileCollision::GentleUpRightLow)));
        assert!(slopes.contains(&((264.0, 88.0), TileCollision::SlopeUpLeft)));
        assert!(outlines.iter().all(|outline| outline.size == (16.0, 16.0)));
    }

    #[test]
    fn test_tiles_of_a_map_with_slopes_change() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1500.0);
        let ground = hill(&mut scene);
        // On the hilltop, and on the ground far from the hill
        let top = sized_entity(
            &mut scene,
            "top",
            (196.0, 48.0),
            (12.0, 16.0),
            dynamic(true),
        );
        let far = sized_entity(
            &mut scene,
            "far",
            (500.0, 80.0),
            (12.0, 16.0),
            dynamic(true),
        );
        physics.load_scene(&scene);
        for _ in 0..60 {
            physics.step(&mut scene);
        }
        assert!(
            (y(&scene, top) - 48.0).abs() < 0.5,
            "y = {}",
            y(&scene, top)
        );

        // The hilltop broken: what was on it falls to the tiles below; what
        // rests elsewhere keeps touching the map (the same collider)
        let set = |scene: &mut Scene, cells: &[(i32, i32)], tile: Option<u32>| {
            let map = scene
                .get_entity_mut(ground)
                .unwrap()
                .tilemap
                .as_mut()
                .unwrap();
            for &(column, row) in cells {
                map.set(column, row, tile).unwrap();
            }
        };
        set(&mut scene, &[(12, 4), (13, 4)], None);
        physics.update_tilemap_cells(scene.get_entity(ground).unwrap(), &[(12, 4), (13, 4)]);
        assert!(physics.get_colliding_entities(far).contains(&ground));
        for _ in 0..60 {
            physics.step(&mut scene);
        }
        assert!(
            (y(&scene, top) - 64.0).abs() < 0.5,
            "y = {}",
            y(&scene, top)
        );
        assert!(physics.get_colliding_entities(far).contains(&ground));
        let slopes = |physics: &PhysicsEngine| {
            physics
                .collider_outlines()
                .iter()
                .filter(|outline| matches!(outline.shape, ColliderShape::Slope(_)))
                .count()
        };
        assert_eq!(slopes(&physics), 8);

        // Without slopes, voxels again; a slope makes them a compound again
        let hill_slopes = [
            (10, 5),
            (11, 4),
            (14, 4),
            (16, 5),
            (24, 5),
            (25, 5),
            (29, 5),
            (30, 5),
        ];
        set(&mut scene, &hill_slopes, Some(0));
        physics.update_tilemap_cells(scene.get_entity(ground).unwrap(), &hill_slopes);
        assert_eq!(slopes(&physics), 0);
        let tiles = physics
            .collider_outlines()
            .iter()
            .filter(|outline| outline.size == (16.0, 16.0))
            .count();
        assert_eq!(tiles, HILL_GROUND + 7 + 2 + 7);
        set(&mut scene, &[(20, 5)], Some(1));
        physics.update_tilemap_cells(scene.get_entity(ground).unwrap(), &[(20, 5)]);
        assert_eq!(slopes(&physics), 1);
        assert!(physics.get_colliding_entities(far).contains(&ground));
    }

    #[test]
    fn test_gravity_scale_changes_while_playing() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1500.0);
        let body = sized_entity(&mut scene, "box", (0.0, 0.0), (10.0, 10.0), dynamic(true));
        physics.load_scene(&scene);
        assert!(physics.set_gravity_scale(body, 0.0));
        for _ in 0..30 {
            physics.step(&mut scene);
        }
        assert_eq!(y(&scene, body), 0.0, "weightless");
        // (Fallen asleep meanwhile: it wakes up)
        assert!(physics.set_gravity_scale(body, 1.0));
        for _ in 0..30 {
            physics.step(&mut scene);
        }
        assert!(y(&scene, body) > 50.0, "falling: y = {}", y(&scene, body));
        assert!(!physics.set_gravity_scale(Uuid::new_v4(), 0.0), "no body");
    }

    // Characters (is_character): moved by their velocity and gravity
    // through the world, standing on the ground

    /// A character: a box of `size` at `top_left`, falling with gravity.
    fn character(scene: &mut Scene, top_left: (f32, f32), size: (f32, f32)) -> Uuid {
        let id = sized_entity(
            scene,
            "character",
            top_left,
            size,
            PhysicsProperties {
                affected_by_gravity: true,
                has_collision: true,
                ..Default::default()
            },
        );
        let entity = scene.get_entity_mut(id).unwrap();
        entity
            .create_attribute(
                "is_character",
                AttributeType::Boolean,
                AttributeValue::Boolean(true),
            )
            .unwrap();
        id
    }

    fn x(scene: &Scene, id: Uuid) -> f32 {
        scene.get_entity(id).unwrap().get_x()
    }

    fn on_floor(physics: &PhysicsEngine, id: Uuid) -> Option<Touch> {
        physics.character_state(id).unwrap().floor
    }

    /// A tilemap of 16 x 16 tiles with the origin at (0, 0) and a tile in
    /// each of these cells.
    fn tiles(scene: &mut Scene, cells: impl IntoIterator<Item = (i32, i32)>) -> Uuid {
        let cells: Vec<(i32, i32)> = cells.into_iter().collect();
        tilemap(scene, (0.0, 0.0), &cells, true)
    }

    /// Steps with the character's horizontal speed set to `vx` before each,
    /// as its script would.
    fn walk(physics: &mut PhysicsEngine, scene: &mut Scene, id: Uuid, vx: f32, steps: usize) {
        for _ in 0..steps {
            let (_, vy) = physics.get_velocity(id).unwrap();
            physics.set_velocity(id, (vx, vy));
            physics.step(scene);
        }
    }

    #[test]
    fn test_characters_land_and_stand_on_the_ground() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1500.0);
        // The ground's top at y = 96
        let ground = tiles(&mut scene, (0..20).map(|column| (column, 6)));
        let walker = character(&mut scene, (40.0, 0.0), (12.0, 16.0));
        physics.load_scene(&scene);
        assert_eq!(physics.character_state(ground), None, "not a character");

        let mut landed = None;
        for step in 0..60 {
            physics.step(&mut scene);
            if landed.is_none() && on_floor(&physics, walker).is_some() {
                landed = Some(step);
            }
        }
        assert!(landed.is_some_and(|step| step < 40), "{:?}", landed);
        let floor = on_floor(&physics, walker).unwrap();
        assert_eq!(floor.entity_id, ground);
        assert!(floor.normal.1 < -0.99, "{:?}", floor.normal);
        // On the ground, its skin's width above it, still
        assert!(
            (y(&scene, walker) - 79.5).abs() < 0.3,
            "y = {}",
            y(&scene, walker)
        );
        assert_eq!(physics.get_velocity(walker), Some((0.0, 0.0)));
        assert!(physics.get_colliding_entities(walker).contains(&ground));
        let state = physics.character_state(walker).unwrap();
        assert!(state.wall.is_none() && state.ceiling.is_none());
    }

    #[test]
    fn test_characters_walk_up_and_down_slopes_at_their_speed() {
        for speed in [120.0_f32, -120.0, 240.0, -240.0] {
            let mut scene = Scene::new("test_scene").unwrap();
            let mut physics = PhysicsEngine::new();
            physics.set_gravity(0.0, 1500.0);
            hill(&mut scene);
            let start = if speed > 0.0 { 60.0 } else { 600.0 };
            let walker = character(&mut scene, (start, 70.0), (12.0, 16.0));
            physics.load_scene(&scene);
            walk(&mut physics, &mut scene, walker, 0.0, 30);
            assert!(on_floor(&physics, walker).is_some());

            // Over both hills, 540 px
            let from = x(&scene, walker);
            let steps = (540.0 / speed.abs() * 60.0).round() as usize;
            let mut off_ground = 0;
            for _ in 0..steps {
                walk(&mut physics, &mut scene, walker, speed, 1);
                let (at_x, at_y) = (x(&scene, walker), y(&scene, walker));
                let depth = depth_in_hill(at_x, at_y, 0.0);
                assert!(
                    depth < 0.5,
                    "speed {}: in the ground at x = {}: {}",
                    speed,
                    at_x,
                    depth
                );
                assert!(
                    depth > -2.5,
                    "speed {}: off the ground at x = {}: {}",
                    speed,
                    at_x,
                    -depth
                );
                if on_floor(&physics, walker).is_none() {
                    off_ground += 1;
                }
            }
            let went = (x(&scene, walker) - from).abs();
            assert!(
                went > 0.97 * 540.0,
                "speed {}: went {} px of 540",
                speed,
                went
            );
            assert!(
                off_ground <= 2,
                "speed {}: {} steps off the ground",
                speed,
                off_ground
            );
        }
    }

    #[test]
    fn test_characters_stand_on_slopes_and_take_steps_as_told() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1500.0);
        hill(&mut scene);
        // On the 45° slope up to the hill's top
        let stander = character(&mut scene, (170.0, 40.0), (12.0, 16.0));
        physics.load_scene(&scene);
        walk(&mut physics, &mut scene, stander, 0.0, 30);
        let landed = x(&scene, stander);
        walk(&mut physics, &mut scene, stander, 0.0, 120);
        assert!(
            (x(&scene, stander) - landed).abs() < 0.2,
            "slid to {}",
            x(&scene, stander)
        );
        let floor = on_floor(&physics, stander).expect("on the slope");
        assert!(
            floor.normal.0 < -0.6 && floor.normal.1 < -0.6,
            "{:?}",
            floor.normal
        );

        // A slope steeper than max_slope is a wall
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1500.0);
        hill(&mut scene);
        let climber = character(&mut scene, (120.0, 70.0), (12.0, 16.0));
        set_float(scene.get_entity_mut(climber).unwrap(), "max_slope", 30.0);
        physics.load_scene(&scene);
        walk(&mut physics, &mut scene, climber, 120.0, 90);
        assert!(
            x(&scene, climber) < 160.0,
            "climbed to x = {}",
            x(&scene, climber)
        );
        let wall = physics
            .character_state(climber)
            .unwrap()
            .wall
            .expect("a wall");
        assert!(wall.normal.0 < -0.6, "{:?}", wall.normal);

        // A step a tile high: a wall, unless it's within step_height
        for (step_height, climbs) in [(0.0, false), (17.0, true)] {
            let mut scene = Scene::new("test_scene").unwrap();
            let mut physics = PhysicsEngine::new();
            physics.set_gravity(0.0, 1500.0);
            tiles(
                &mut scene,
                (0..30)
                    .map(|column| (column, 6))
                    .chain((10..30).map(|column| (column, 5))),
            );
            let walker = character(&mut scene, (100.0, 70.0), (12.0, 24.0));
            set_float(
                scene.get_entity_mut(walker).unwrap(),
                "step_height",
                step_height,
            );
            physics.load_scene(&scene);
            walk(&mut physics, &mut scene, walker, 120.0, 90);
            assert_eq!(
                x(&scene, walker) > 200.0,
                climbs,
                "step_height {}: x = {}",
                step_height,
                x(&scene, walker)
            );
        }
    }

    #[test]
    fn test_characters_stop_at_walls_and_ceilings() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1500.0);
        // The ground's top at y = 96, a wall's left side at x = 320, a
        // ceiling's bottom at y = 64 from x = 32 to 144
        let level = tiles(
            &mut scene,
            (0..40)
                .map(|column| (column, 6))
                .chain((2..6).map(|row| (20, row)))
                .chain((2..9).map(|column| (column, 3))),
        );
        let runner = character(&mut scene, (280.0, 70.0), (12.0, 16.0));
        let jumper = character(&mut scene, (60.0, 70.0), (12.0, 16.0));
        physics.load_scene(&scene);
        walk(&mut physics, &mut scene, runner, 0.0, 30);

        walk(&mut physics, &mut scene, runner, 120.0, 40);
        assert!(
            (x(&scene, runner) - 307.5).abs() < 0.3,
            "x = {}",
            x(&scene, runner)
        );
        let wall = physics
            .character_state(runner)
            .unwrap()
            .wall
            .expect("at the wall");
        assert_eq!(wall.entity_id, level);
        assert!(wall.normal.0 < -0.99, "{:?}", wall.normal);
        assert_eq!(
            physics.get_velocity(runner).unwrap().0,
            0.0,
            "its run stopped"
        );
        assert!(on_floor(&physics, runner).is_some(), "still on the ground");
        // Jumping into the wall, it goes up along it and back down: it
        // doesn't stick to it
        physics.set_velocity(runner, (120.0, -400.0));
        let mut highest = f32::MAX;
        for _ in 0..60 {
            let (_, vy) = physics.get_velocity(runner).unwrap();
            physics.set_velocity(runner, (120.0, vy));
            physics.step(&mut scene);
            highest = highest.min(y(&scene, runner));
        }
        assert!(highest < 40.0, "rose to y = {}", highest);
        assert!(
            (y(&scene, runner) - 79.5).abs() < 0.3,
            "y = {}",
            y(&scene, runner)
        );
        assert!(on_floor(&physics, runner).is_some());

        // Jumping into the ceiling: its rise stops there, and it falls back
        physics.set_velocity(jumper, (0.0, -500.0));
        let mut bumped = false;
        let mut highest = f32::MAX;
        for _ in 0..40 {
            physics.step(&mut scene);
            highest = highest.min(y(&scene, jumper));
            bumped |= physics.character_state(jumper).unwrap().ceiling.is_some();
        }
        assert!(bumped);
        assert!(highest >= 64.0, "into the ceiling: y = {}", highest);
        assert!(on_floor(&physics, jumper).is_some(), "back down");
    }

    #[test]
    fn test_characters_land_on_one_way_tiles_only_from_above() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1500.0);
        // The ground's top at y = 160; planks from y = 80 to 96 over x 64 to
        // 192, and from y = 144 to 160 over x 240 to 288, on the ground
        tiles(&mut scene, (0..30).map(|column| (column, 10)));
        let planks = tiles(
            &mut scene,
            (4..12)
                .map(|column| (column, 5))
                .chain((15..18).map(|column| (column, 9))),
        );
        set_tile_kind(&mut scene, planks, TileCollision::OneWay);
        let jumper = character(&mut scene, (100.0, 130.0), (12.0, 16.0));
        physics.load_scene(&scene);
        walk(&mut physics, &mut scene, jumper, 0.0, 30);
        assert!(
            (y(&scene, jumper) - 143.5).abs() < 0.3,
            "y = {}",
            y(&scene, jumper)
        );
        assert!(!physics.drop_through_platforms(jumper), "solid ground");

        // Up through the planks, and down onto them
        physics.set_velocity(jumper, (0.0, -550.0));
        for _ in 0..60 {
            physics.step(&mut scene);
            let state = physics.character_state(jumper).unwrap();
            assert!(state.ceiling.is_none(), "hit the planks from below");
        }
        assert!(
            (y(&scene, jumper) - 63.5).abs() < 0.3,
            "y = {}",
            y(&scene, jumper)
        );
        assert_eq!(on_floor(&physics, jumper).unwrap().entity_id, planks);
        assert!(physics.get_colliding_entities(jumper).contains(&planks));

        // Down drops through them, onto the ground
        assert!(physics.drop_through_platforms(jumper));
        walk(&mut physics, &mut scene, jumper, 0.0, 60);
        assert!(
            (y(&scene, jumper) - 143.5).abs() < 0.3,
            "y = {}",
            y(&scene, jumper)
        );

        // Planks at its height, it walks through, staying on the ground
        walk(&mut physics, &mut scene, jumper, 240.0, 60);
        assert!(x(&scene, jumper) > 330.0, "x = {}", x(&scene, jumper));
        assert!(
            (y(&scene, jumper) - 143.5).abs() < 0.3,
            "y = {}",
            y(&scene, jumper)
        );
    }

    #[test]
    fn test_characters_ride_moving_platforms_and_push_crates() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1500.0);
        let platform = sized_entity(
            &mut scene,
            "platform",
            (100.0, 200.0),
            (96.0, 16.0),
            fixed(),
        );
        scene
            .get_entity_mut(platform)
            .unwrap()
            .create_attribute(
                "is_kinematic",
                AttributeType::Boolean,
                AttributeValue::Boolean(true),
            )
            .unwrap();
        let rider = character(&mut scene, (140.0, 150.0), (12.0, 16.0));
        physics.load_scene(&scene);
        walk(&mut physics, &mut scene, rider, 0.0, 30);
        assert_eq!(on_floor(&physics, rider).unwrap().entity_id, platform);

        for velocity in [(60.0, 0.0), (0.0, -60.0), (0.0, 60.0), (-60.0, 30.0)] {
            physics.set_velocity(platform, velocity);
            let from = (x(&scene, rider), y(&scene, rider));
            let mut off = 0;
            for _ in 0..60 {
                physics.step(&mut scene);
                if on_floor(&physics, rider).is_none() {
                    off += 1;
                }
            }
            let moved = (x(&scene, rider) - from.0, y(&scene, rider) - from.1);
            assert!(
                (moved.0 - velocity.0).abs() < 3.0 && (moved.1 - velocity.1).abs() < 3.0,
                "on a platform going {:?}: moved {:?}",
                velocity,
                moved
            );
            assert!(off <= 1, "{:?}: off it {} steps", velocity, off);
        }

        // A crate in its way is pushed along
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1500.0);
        tiles(&mut scene, (0..40).map(|column| (column, 6)));
        let pusher = character(&mut scene, (150.0, 70.0), (12.0, 16.0));
        let crate_box = sized_entity(
            &mut scene,
            "crate",
            (200.0, 80.0),
            (16.0, 16.0),
            dynamic(true),
        );
        physics.load_scene(&scene);
        walk(&mut physics, &mut scene, pusher, 0.0, 30);
        walk(&mut physics, &mut scene, pusher, 120.0, 90);
        assert!(
            x(&scene, crate_box) > 230.0,
            "crate at x = {}",
            x(&scene, crate_box)
        );
        assert!(
            x(&scene, pusher) + 12.0 <= x(&scene, crate_box) + 1.0,
            "went into it"
        );
    }

    #[test]
    fn test_characters_enter_trigger_zones_and_take_impulses() {
        let mut scene = Scene::new("test_scene").unwrap();
        let mut physics = PhysicsEngine::new();
        physics.set_gravity(0.0, 1000.0);
        tiles(&mut scene, (0..40).map(|column| (column, 6)));
        let zone = sized_entity(&mut scene, "zone", (200.0, 40.0), (32.0, 56.0), fixed());
        scene
            .get_entity_mut(zone)
            .unwrap()
            .create_attribute(
                "is_sensor",
                AttributeType::Boolean,
                AttributeValue::Boolean(true),
            )
            .unwrap();
        let walker = character(&mut scene, (150.0, 70.0), (12.0, 16.0));
        physics.load_scene(&scene);
        walk(&mut physics, &mut scene, walker, 0.0, 30);
        assert!(!physics.get_colliding_entities(walker).contains(&zone));
        walk(&mut physics, &mut scene, walker, 120.0, 30);
        assert!(physics.get_colliding_entities(walker).contains(&zone));

        // An impulse changes its velocity by the impulse over its mass
        // (12 x 16 x 1); in the air, gravity adds 1000 px/s a second
        physics.set_position(walker, 100.0, -400.0);
        assert_eq!(on_floor(&physics, walker), None, "teleported");
        physics.set_velocity(walker, (0.0, 0.0));
        physics.apply_impulse(walker, (192.0 * 50.0, 0.0));
        assert_eq!(physics.get_velocity(walker), Some((50.0, 0.0)));
        for _ in 0..30 {
            physics.step(&mut scene);
        }
        let (vx, vy) = physics.get_velocity(walker).unwrap();
        assert!(vx == 50.0 && (vy - 500.0).abs() < 1.0, "({}, {})", vx, vy);
        // Without gravity it goes on as it goes
        assert!(physics.set_gravity_scale(walker, 0.0));
        physics.step(&mut scene);
        let before = physics.get_velocity(walker).unwrap();
        physics.step(&mut scene);
        assert_eq!(physics.get_velocity(walker).unwrap(), before);
    }
}

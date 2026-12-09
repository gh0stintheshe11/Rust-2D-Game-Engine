mod common;

#[cfg(test)]
mod tests {
    use mlua::Lua;

    #[test]
    fn test_run_simple_script() {
        // Test a simple Lua script that adds two numbers
        let lua = Lua::new();
        let script = r#"
            x = 10
            y = 20
            result = x + y
        "#;

        let result = lua.load(script).exec();
        assert!(result.is_ok(), "Failed to run a simple Lua script");
    }

    #[test]
    fn test_run_script_with_error() {
        // Test a Lua script that tries to use an undefined variable
        let lua = Lua::new();
        let script = r#"
            x = 10
            if y == nil then
                y = 0  -- Assign a default value if 'y' is undefined
            end
            result = x + y
        "#;

        let result = lua.load(script).exec();
        assert!(
            result.is_ok(),
            "Expected Lua to handle undefined variables as nil, but it failed"
        );
    }

    #[test]
    fn test_lua_math_operations() {
        // Test a Lua script performing math operations
        let script = r#"
            result = (10 * 5) / 2 - 7
        "#;

        let lua = Lua::new();
        lua.load(script).exec().unwrap();
        let result: f64 = lua.globals().get("result").unwrap();
        assert_eq!(result, 18.0, "Math operation failed in Lua");
    }

    #[test]
    fn test_pass_data_to_lua() {
        // Test passing data to Lua
        let lua = Lua::new();
        let globals = lua.globals();
        globals.set("x", 50).unwrap();
        globals.set("y", 100).unwrap();

        lua.load(
            r#"
            result = x + y
        "#,
        )
        .exec()
        .unwrap();

        let result: i32 = lua.globals().get("result").unwrap();
        assert_eq!(result, 150, "Failed to pass data to Lua script");
    }

    #[test]
    fn test_return_data_from_lua() {
        // Test returning data from Lua to Rust
        let lua = Lua::new();
        lua.load(
            r#"
            function add(a, b)
                return a + b
            end
        "#,
        )
        .exec()
        .unwrap();

        let add: mlua::Function = lua.globals().get("add").unwrap();
        let result: i32 = add.call((10, 20)).unwrap();
        assert_eq!(result, 30, "Failed to return correct data from Lua");
    }

    #[test]
    fn test_complex_script() {
        // Test running a more complex Lua script (basic object simulation)
        let script = r#"
            obj = {
                x = 0,
                y = 0,
                vx = 1,
                vy = 1
            }

            function update_position(obj)
                obj.x = obj.x + obj.vx
                obj.y = obj.y + obj.vy
            end

            update_position(obj)
        "#;

        let lua = Lua::new();
        lua.load(script).exec().unwrap();

        let obj: mlua::Table = lua.globals().get("obj").unwrap();
        let x: i32 = obj.get("x").unwrap();
        let y: i32 = obj.get("y").unwrap();

        assert_eq!(x, 1, "Object x-coordinate was not updated correctly");
        assert_eq!(y, 1, "Object y-coordinate was not updated correctly");
    }

    #[test]
    fn test_handle_error_in_lua_script() {
        // Test Lua's handling of division by zero
        let lua = Lua::new();
        let script = r#"
            function divide(a, b)
                return a / b
            end

            result = divide(10, 0)
        "#;

        lua.load(script).exec().unwrap();
        let result: f64 = lua.globals().get("result").unwrap();
        assert!(
            result.is_infinite(),
            "Expected Lua to return 'inf' on division by zero, but got: {}",
            result
        );
    }
}

/// Integration tests for the engine's scripting session
/// (persistent VM, per-script environments, safe engine bindings).
#[cfg(test)]
mod session_tests {
    use rust_2d_game_engine::audio::AudioEngine;
    use rust_2d_game_engine::input::InputHandler;
    use rust_2d_game_engine::physics::PhysicsEngine;
    use rust_2d_game_engine::scene::SceneManager;
    use rust_2d_game_engine::scripting::LuaScripting;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    struct TestSession {
        lua: LuaScripting,
        scene_manager: Rc<RefCell<SceneManager>>,
        physics: Rc<RefCell<PhysicsEngine>>,
        input: Rc<RefCell<InputHandler>>,
        audio: Rc<RefCell<AudioEngine>>,
        scene_id: uuid::Uuid,
        script_dir: PathBuf,
        // Removes script_dir when the session ends
        _script_dir_guard: tempfile::TempDir,
    }

    fn setup(test_name: &str) -> TestSession {
        setup_with_audio(test_name, AudioEngine::new())
    }

    fn setup_with_audio(test_name: &str, audio_engine: AudioEngine) -> TestSession {
        setup_with_scenes(test_name, audio_engine, |_, _| {})
    }

    /// A session whose scenes `build` fills in before it starts (`spawn`
    /// copies templates as they were then); gets the scene manager and the
    /// active scene's id.
    fn setup_with_scenes(
        test_name: &str,
        audio_engine: AudioEngine,
        build: impl FnOnce(&mut SceneManager, uuid::Uuid),
    ) -> TestSession {
        let script_dir_guard =
            super::common::temp_folder(&format!("rust2d_engine_test_{}_", test_name));
        let script_dir = script_dir_guard.path().to_path_buf();

        let mut manager = SceneManager::new();
        let scene_id = manager.create_scene("test_scene").unwrap();
        manager.set_active_scene(scene_id).unwrap();
        build(&mut manager, scene_id);

        let scene_manager = Rc::new(RefCell::new(manager));
        let physics_engine = Rc::new(RefCell::new(PhysicsEngine::new()));
        let input_handler = Rc::new(RefCell::new(InputHandler::new()));
        let audio_engine = Rc::new(RefCell::new(audio_engine));

        let mut lua = LuaScripting::new();
        lua.start_session(
            Rc::clone(&scene_manager),
            Rc::clone(&physics_engine),
            Rc::clone(&input_handler),
            Rc::clone(&audio_engine),
        )
        .expect("Failed to start Lua session");

        TestSession {
            lua,
            scene_manager,
            physics: physics_engine,
            input: input_handler,
            audio: audio_engine,
            scene_id,
            script_dir,
            _script_dir_guard: script_dir_guard,
        }
    }

    fn add_scripted_entity(session: &TestSession, name: &str, script_source: &str) -> uuid::Uuid {
        let script_path = session.script_dir.join(format!("{}.lua", name));
        std::fs::write(&script_path, script_source).unwrap();

        let mut manager = session.scene_manager.borrow_mut();
        let scene = manager.get_scene_mut(session.scene_id).unwrap();
        let entity_id = scene.create_entity(name).unwrap();
        scene
            .get_entity_mut(entity_id)
            .unwrap()
            .set_script(script_path)
            .unwrap();
        entity_id
    }

    #[test]
    fn test_script_state_persists_across_frames() {
        let mut session = setup("state_persists");
        add_scripted_entity(
            &session,
            "counter",
            r#"
            function update(scene_id, entity_id)
                if script_state.state.count == nil then
                    script_state.state.count = 0
                end
                script_state.state.count = script_state.state.count + 1
            end
            "#,
        );

        for _ in 0..3 {
            session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        }

        let count: i64 = session
            .lua
            .lua()
            .load("return script_state.state.count")
            .eval()
            .unwrap();
        assert_eq!(count, 3, "script_state should persist across frames");
    }

    #[test]
    fn test_script_can_spawn_entities_mid_frame() {
        let mut session = setup("spawn_mid_frame");
        add_scripted_entity(
            &session,
            "spawner",
            r#"
            function update(scene_id, entity_id)
                local id = add_entity(scene_id, "spawned_" .. tostring(math.random(1, 100000)))
                set_x(scene_id, id, 42.0)
            end
            "#,
        );

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        let manager = session.scene_manager.borrow();
        let scene = manager.get_scene(session.scene_id).unwrap();
        // 1 default camera + 1 spawner + 2 spawned entities
        assert_eq!(
            scene.entities.len(),
            4,
            "Scripts should be able to add entities while running"
        );
    }

    #[test]
    fn test_failing_script_does_not_block_others() {
        let mut session = setup("error_isolation");
        add_scripted_entity(
            &session,
            "a_broken",
            r#"
            function update(scene_id, entity_id)
                error("intentional failure")
            end
            "#,
        );
        add_scripted_entity(
            &session,
            "b_working",
            r#"
            function update(scene_id, entity_id)
                script_state.state.worked = true
            end
            "#,
        );

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        let worked: bool = session
            .lua
            .lua()
            .load("return script_state.state.worked == true")
            .eval()
            .unwrap();
        assert!(
            worked,
            "A failing script must not prevent later scripts from running"
        );
    }

    #[test]
    fn test_scripts_have_isolated_update_functions() {
        let mut session = setup("env_isolation");
        // Both scripts define update(); with shared globals the second would
        // overwrite the first. Each must run its own version.
        add_scripted_entity(
            &session,
            "first",
            r#"
            function update(scene_id, entity_id)
                script_state.state.first = (script_state.state.first or 0) + 1
            end
            "#,
        );
        add_scripted_entity(
            &session,
            "second",
            r#"
            function update(scene_id, entity_id)
                script_state.state.second = (script_state.state.second or 0) + 1
            end
            "#,
        );

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        let (first, second): (i64, i64) = session
            .lua
            .lua()
            .load("return script_state.state.first or 0, script_state.state.second or 0")
            .eval()
            .unwrap();
        assert_eq!(first, 1, "first script's update() should have run");
        assert_eq!(second, 1, "second script's update() should have run");
    }

    #[test]
    fn test_collision_query_and_end_game() {
        use rust_2d_game_engine::scene::PhysicsProperties;

        let mut session = setup("collision_end_game");

        // Two physical entities: a fixed obstacle and a player dropped onto
        // it from above. (Spawning bodies deeply overlapped is degenerate -
        // the solver can produce NaN positions - so simulate a real fall.)
        let (obstacle_id, player_id) = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let obstacle_id = scene
                .create_physical_entity(
                    "obstacle",
                    (0.0, 0.0, 0.0),
                    PhysicsProperties {
                        is_movable: false,
                        has_collision: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            let player_id = scene
                .create_physical_entity(
                    "player",
                    // Directly above the obstacle; +Y is down, so it falls onto it
                    (0.0, -3.0, 0.0),
                    PhysicsProperties {
                        is_movable: true,
                        affected_by_gravity: true,
                        has_collision: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            (obstacle_id, player_id)
        };

        // The player's script ends the game when touching the obstacle
        let script_path = session.script_dir.join("player.lua");
        std::fs::write(
            &script_path,
            r#"
            function update(scene_id, entity_id)
                local hits = get_colliding_entities(entity_id)
                for i = 1, #hits do
                    if get_entity_name(scene_id, hits[i]) == "obstacle" then
                        end_game()
                    end
                end
            end
            "#,
        )
        .unwrap();
        {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            scene
                .get_entity_mut(player_id)
                .unwrap()
                .set_script(script_path)
                .unwrap();
        }

        // Register bodies and step until the player lands on the obstacle
        {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let mut physics = session.physics.borrow_mut();
            physics.add_entity(scene.get_entity(obstacle_id).unwrap());
            physics.add_entity(scene.get_entity(player_id).unwrap());

            let mut touched = false;
            for _ in 0..240 {
                physics.step(scene);
                if physics
                    .get_colliding_entities(player_id)
                    .contains(&obstacle_id)
                {
                    touched = true;
                    break;
                }
            }
            assert!(touched, "player should land on the obstacle within 4s");
        }

        assert!(
            !session.lua.take_game_stop_request(),
            "no stop should be requested before scripts run"
        );

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        assert!(
            session.lua.take_game_stop_request(),
            "script should detect the collision and request end_game"
        );
        assert!(
            !session.lua.take_game_stop_request(),
            "the stop request flag must clear after being taken"
        );
    }

    #[test]
    fn test_generic_attribute_access() {
        use rust_2d_game_engine::scene::{AttributeType, AttributeValue};

        let mut session = setup("attribute_access");

        // An entity with designer-defined attributes of each kind
        let entity_id = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let id = scene.create_entity("player").unwrap();
            let entity = scene.get_entity_mut(id).unwrap();
            entity
                .create_attribute("speed", AttributeType::Float, AttributeValue::Float(10.0))
                .unwrap();
            entity
                .create_attribute(
                    "alive",
                    AttributeType::Boolean,
                    AttributeValue::Boolean(true),
                )
                .unwrap();
            entity
                .create_attribute(
                    "title",
                    AttributeType::String,
                    AttributeValue::String("rookie".into()),
                )
                .unwrap();
            entity
                .create_attribute(
                    "spawn",
                    AttributeType::Vector2,
                    AttributeValue::Vector2(3.0, 4.0),
                )
                .unwrap();
            id
        };

        add_scripted_entity(
            &session,
            "logic",
            r#"
            function update(scene_id, entity_id)
                -- read every type, transform, write back
                local target = script_state.state.target
                local speed = get_attribute(scene_id, target, "speed")
                set_attribute(scene_id, target, "speed", speed * 2)
                set_attribute(scene_id, target, "alive", false)
                set_attribute(scene_id, target, "title", "veteran")
                local spawn = get_attribute(scene_id, target, "spawn")
                set_attribute(scene_id, target, "spawn", { x = spawn.x + 1, y = spawn.y + 1 })

                -- built-in x attribute is readable/writable too
                set_attribute(scene_id, target, "x", 42.0)

                -- probing
                script_state.state.has_speed = has_attribute(scene_id, target, "speed")
                script_state.state.has_nope = has_attribute(scene_id, target, "nope")
                script_state.state.missing = get_attribute(scene_id, target, "nope") == nil
            end
            "#,
        );

        session
            .lua
            .lua()
            .load(format!("script_state.state.target = '{}'", entity_id))
            .exec()
            .unwrap();

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        let manager = session.scene_manager.borrow();
        let scene = manager.get_scene(session.scene_id).unwrap();
        let entity = scene.get_entity(entity_id).unwrap();
        assert_eq!(
            entity.get_attribute_by_name("speed").unwrap().value,
            AttributeValue::Float(20.0)
        );
        assert_eq!(
            entity.get_attribute_by_name("alive").unwrap().value,
            AttributeValue::Boolean(false)
        );
        assert_eq!(
            entity.get_attribute_by_name("title").unwrap().value,
            AttributeValue::String("veteran".into())
        );
        assert_eq!(
            entity.get_attribute_by_name("spawn").unwrap().value,
            AttributeValue::Vector2(4.0, 5.0)
        );
        assert_eq!(entity.get_x(), 42.0);

        let (has_speed, has_nope, missing): (bool, bool, bool) = session
            .lua
            .lua()
            .load(
                "return script_state.state.has_speed, script_state.state.has_nope, \
                 script_state.state.missing",
            )
            .eval()
            .unwrap();
        assert!(has_speed);
        assert!(!has_nope);
        assert!(missing, "get_attribute on a missing attribute returns nil");
    }

    #[test]
    fn test_set_attribute_type_mismatch_errors() {
        use rust_2d_game_engine::scene::{AttributeType, AttributeValue};

        let mut session = setup("attribute_type_mismatch");

        let entity_id = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let id = scene.create_entity("typed").unwrap();
            scene
                .get_entity_mut(id)
                .unwrap()
                .create_attribute("speed", AttributeType::Float, AttributeValue::Float(1.0))
                .unwrap();
            id
        };

        add_scripted_entity(
            &session,
            "bad_write",
            r#"
            function update(scene_id, entity_id)
                local ok = pcall(set_attribute, scene_id, script_state.state.target, "speed", "fast")
                script_state.state.write_rejected = not ok
            end
            "#,
        );

        session
            .lua
            .lua()
            .load(format!("script_state.state.target = '{}'", entity_id))
            .exec()
            .unwrap();
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        let rejected: bool = session
            .lua
            .lua()
            .load("return script_state.state.write_rejected == true")
            .eval()
            .unwrap();
        assert!(
            rejected,
            "writing a string into a Float attribute must fail"
        );

        let manager = session.scene_manager.borrow();
        let scene = manager.get_scene(session.scene_id).unwrap();
        assert_eq!(
            scene
                .get_entity(entity_id)
                .unwrap()
                .get_attribute_by_name("speed")
                .unwrap()
                .value,
            AttributeValue::Float(1.0),
            "the attribute must be unchanged after a rejected write"
        );
    }

    #[test]
    fn test_init_runs_once_before_update() {
        let mut session = setup("init_hook");
        add_scripted_entity(
            &session,
            "lifecycle",
            r#"
            function init(scene_id, entity_id)
                script_state.state.inits = (script_state.state.inits or 0) + 1
                script_state.state.init_before_update = script_state.state.updates == nil
            end

            function update(scene_id, entity_id)
                script_state.state.updates = (script_state.state.updates or 0) + 1
            end
            "#,
        );

        for _ in 0..3 {
            session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        }

        let (inits, updates, ordered): (i64, i64, bool) = session
            .lua
            .lua()
            .load(
                "return script_state.state.inits, script_state.state.updates, \
                 script_state.state.init_before_update == true",
            )
            .eval()
            .unwrap();
        assert_eq!(inits, 1, "init() must run exactly once per entity");
        assert_eq!(updates, 3, "update() must run every frame");
        assert!(ordered, "init() must run before the first update()");
    }

    #[test]
    fn test_on_collision_fires_once_per_contact() {
        use rust_2d_game_engine::scene::PhysicsProperties;

        let mut session = setup("on_collision_hook");

        // A fixed obstacle and a player dropped onto it
        let (obstacle_id, player_id) = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let obstacle_id = scene
                .create_physical_entity(
                    "obstacle",
                    (0.0, 0.0, 0.0),
                    PhysicsProperties {
                        is_movable: false,
                        has_collision: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            let player_id = scene
                .create_physical_entity(
                    "player",
                    (0.0, -3.0, 0.0),
                    PhysicsProperties {
                        is_movable: true,
                        affected_by_gravity: true,
                        has_collision: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            (obstacle_id, player_id)
        };

        let script_path = session.script_dir.join("collider.lua");
        std::fs::write(
            &script_path,
            r#"
            function update(scene_id, entity_id) end

            function on_collision(scene_id, entity_id, other_id)
                script_state.state.hits = (script_state.state.hits or 0) + 1
                script_state.state.last_other = get_entity_name(scene_id, other_id)
            end
            "#,
        )
        .unwrap();
        {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            scene
                .get_entity_mut(player_id)
                .unwrap()
                .set_script(script_path)
                .unwrap();
        }

        {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let mut physics = session.physics.borrow_mut();
            physics.add_entity(scene.get_entity(obstacle_id).unwrap());
            physics.add_entity(scene.get_entity(player_id).unwrap());
        }

        // Simulate frames like the runtime: scripts, physics, collision hooks
        for _ in 0..240 {
            session.lua.run_scripts_for_scene(session.scene_id).unwrap();
            {
                let mut manager = session.scene_manager.borrow_mut();
                let scene = manager.get_scene_mut(session.scene_id).unwrap();
                session.physics.borrow_mut().step(scene);
            }
            session
                .lua
                .dispatch_collision_events(session.scene_id)
                .unwrap();
        }

        let (hits, other): (i64, String) = session
            .lua
            .lua()
            .load("return script_state.state.hits or 0, script_state.state.last_other or ''")
            .eval()
            .unwrap();
        assert_eq!(
            hits, 1,
            "on_collision must fire once when contact begins, not every frame"
        );
        assert_eq!(other, "obstacle");
    }

    #[test]
    fn test_audio_bindings_fail_gracefully() {
        let mut session = setup("audio_bindings");
        add_scripted_entity(
            &session,
            "noisy",
            r#"
            function update(scene_id, entity_id)
                -- Missing file (and possibly no audio device): must return
                -- nil rather than raise an error
                script_state.state.play_result = play_sound("assets/sounds/missing.ogg")
                script_state.state.survived = true
                stop_all_sounds()
            end
            "#,
        );

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        let (survived, silent): (bool, bool) = session
            .lua
            .lua()
            .load(
                "return script_state.state.survived == true, \
                 script_state.state.play_result == nil",
            )
            .eval()
            .unwrap();
        assert!(survived, "audio calls must not raise errors");
        assert!(silent, "unplayable sound returns nil");
    }

    #[test]
    fn test_create_physical_entity_applies_position() {
        let mut session = setup("cpe_position");
        add_scripted_entity(
            &session,
            "spawner",
            r#"
            function update(scene_id, entity_id)
                if script_state.state.spawned == nil then
                    script_state.state.spawned =
                        create_physical_entity(scene_id, "box", 12.0, 34.0, 2.0)
                end
            end
            "#,
        );

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        let spawned: String = session
            .lua
            .lua()
            .load("return script_state.state.spawned")
            .eval()
            .unwrap();
        let spawned_id = uuid::Uuid::parse_str(&spawned).unwrap();

        let manager = session.scene_manager.borrow();
        let scene = manager.get_scene(session.scene_id).unwrap();
        let entity = scene.get_entity(spawned_id).unwrap();
        assert_eq!(entity.get_x(), 12.0, "spawn x must be applied");
        assert_eq!(entity.get_y(), 34.0, "spawn y must be applied");
        assert_eq!(entity.get_z(), 2.0, "spawn z must be applied");
    }

    #[test]
    fn test_remove_entity_also_removes_physics_body() {
        let mut session = setup("remove_body");
        add_scripted_entity(
            &session,
            "spawner",
            r#"
            function update(scene_id, entity_id)
                if script_state.state.box == nil then
                    local box = create_physical_entity(scene_id, "box", 0.0, 0.0, 0.0)
                    add_entity_to_physics_engine(box)
                    script_state.state.box = box
                else
                    remove_entity(scene_id, script_state.state.box)
                end
            end
            "#,
        );

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        assert_eq!(session.physics.borrow().rigid_body_count(), 1);

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        assert_eq!(
            session.physics.borrow().rigid_body_count(),
            0,
            "the body must go away with the entity"
        );
    }

    #[test]
    fn test_position_setters_move_physics_bodies() {
        let mut session = setup("teleport");
        add_scripted_entity(
            &session,
            "teleporter",
            r#"
            function update(scene_id, entity_id)
                if script_state.state.box == nil then
                    local box = create_physical_entity(scene_id, "box", 0.0, 0.0, 0.0)
                    add_entity_to_physics_engine(box)
                    script_state.state.box = box
                else
                    set_position(scene_id, script_state.state.box, 300.0, 40.0)
                end
            end
            "#,
        );

        // Frame 1 spawns, frame 2 teleports; the physics step afterwards
        // must keep the new position instead of snapping back
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            session.physics.borrow_mut().step(scene);
        }

        let box_id: String = session
            .lua
            .lua()
            .load("return script_state.state.box")
            .eval()
            .unwrap();
        let box_id = uuid::Uuid::parse_str(&box_id).unwrap();
        let manager = session.scene_manager.borrow();
        let entity = manager
            .get_scene(session.scene_id)
            .unwrap()
            .get_entity(box_id)
            .unwrap();
        assert!(
            (entity.get_x() - 300.0).abs() < 1.0,
            "x = {}",
            entity.get_x()
        );
        assert!(
            entity.get_y() >= 40.0 && entity.get_y() < 41.0,
            "y = {}",
            entity.get_y()
        );
    }

    fn console_contains(text: &str) -> bool {
        rust_2d_game_engine::logger::LOGGER
            .get_console_messages()
            .iter()
            .any(|message| message.text.contains(text))
    }

    /// Rewrite a script file and push its modification time forward, so the
    /// change is detected even on coarse-grained file systems.
    fn rewrite_script(session: &TestSession, name: &str, source: &str) {
        let path = session.script_dir.join(format!("{}.lua", name));
        std::fs::write(&path, source).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(10);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
    }

    fn state<T: mlua::FromLua>(session: &TestSession, key: &str) -> T {
        session
            .lua
            .lua()
            .load(format!("return script_state.state.{}", key))
            .eval()
            .unwrap()
    }

    #[test]
    fn test_sandbox_hides_unsafe_libraries() {
        let mut session = setup("sandbox");
        add_scripted_entity(
            &session,
            "probe",
            r#"
            function update(scene_id, entity_id)
                local s = script_state.state
                s.io = io == nil
                s.execute = os.execute == nil
                s.remove = os.remove == nil
                s.exit = os.exit == nil
                -- The engine's require loads the project's modules; Lua's
                -- package (package.loadlib loads native code) isn't there
                s.package = package == nil
                s.dofile = dofile == nil
                s.clock = type(os.clock()) == "number"
                s.binary = load(string.dump(function() end)) == nil
            end
            "#,
        );
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        for key in [
            "io", "execute", "remove", "exit", "package", "dofile", "clock", "binary",
        ] {
            assert!(
                state::<bool>(&session, key),
                "sandbox check failed: {}",
                key
            );
        }
    }

    #[test]
    fn test_runaway_scripts_are_aborted() {
        let mut session = setup("runaway");
        add_scripted_entity(
            &session,
            "a_loop",
            "function update(scene_id, entity_id) while true do end end",
        );
        add_scripted_entity(
            &session,
            "b_coroutine_loop",
            r#"
            function update(scene_id, entity_id)
                coroutine.wrap(function() while true do end end)()
            end
            "#,
        );
        add_scripted_entity(
            &session,
            "c_survivor",
            "function update(scene_id, entity_id) script_state.state.alive = true end",
        );

        let started = std::time::Instant::now();
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        assert!(state::<bool>(&session, "alive"), "other scripts still run");
        assert!(console_contains("infinite loop"));
    }

    #[test]
    fn test_set_attribute_never_reenters_lua_while_borrowed() {
        // A table whose __index calls back into the engine must not panic
        // with "already borrowed": the value is read before borrowing
        let mut session = setup("reentrant");
        let entity_id = add_scripted_entity(
            &session,
            "reentrant",
            r#"
            function update(scene_id, entity_id)
                local sneaky = setmetatable({}, {__index = function()
                    return get_attribute(scene_id, entity_id, "x")
                end})
                script_state.state.ok = pcall(set_attribute, scene_id, entity_id, "spawn", sneaky)
                set_attribute(scene_id, entity_id, "spawn", {x = 3, y = 4})
            end
            "#,
        );
        session
            .scene_manager
            .borrow_mut()
            .get_scene_mut(session.scene_id)
            .unwrap()
            .get_entity_mut(entity_id)
            .unwrap()
            .create_attribute(
                "spawn",
                rust_2d_game_engine::scene::AttributeType::Vector2,
                rust_2d_game_engine::scene::AttributeValue::Vector2(0.0, 0.0),
            )
            .unwrap();

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        assert!(
            !state::<bool>(&session, "ok"),
            "a non-vector table is rejected"
        );
        let manager = session.scene_manager.borrow();
        let entity = manager
            .get_scene(session.scene_id)
            .unwrap()
            .get_entity(entity_id)
            .unwrap();
        assert_eq!(
            entity.get_attribute_by_name("spawn").unwrap().value,
            rust_2d_game_engine::scene::AttributeValue::Vector2(3.0, 4.0)
        );
    }

    #[test]
    fn test_hot_reload_keeps_script_variables() {
        let mut session = setup("hot_reload");
        add_scripted_entity(
            &session,
            "mover",
            r#"
            function init(scene_id, entity_id) speed = 5 end
            function update(scene_id, entity_id) script_state.state.seen = speed end
            "#,
        );
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        assert_eq!(state::<i64>(&session, "seen"), 5);

        // Edited while playing: init doesn't run again, but `speed` survives
        rewrite_script(
            &session,
            "mover",
            r#"
            function init(scene_id, entity_id) speed = 5 end
            function update(scene_id, entity_id) script_state.state.seen = speed * 2 end
            "#,
        );
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        assert_eq!(state::<i64>(&session, "seen"), 10);

        // A broken edit keeps the last good version running
        rewrite_script(&session, "mover", "function update(scene_id, entity_id");
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        assert_eq!(state::<i64>(&session, "seen"), 10);
        assert!(console_contains("The previous version keeps running"));
    }

    #[test]
    fn test_failed_init_pauses_the_entity() {
        let mut session = setup("init_fails");
        add_scripted_entity(
            &session,
            "fragile",
            r#"
            function init(scene_id, entity_id) error("boom") end
            function update(scene_id, entity_id)
                script_state.state.updates = (script_state.state.updates or 0) + 1
            end
            "#,
        );
        for _ in 0..3 {
            session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        }
        let updates: Option<i64> = state(&session, "updates");
        assert_eq!(updates, None, "update must not run after a failed init");
    }

    #[test]
    fn test_print_goes_to_the_console() {
        let mut session = setup("print");
        add_scripted_entity(
            &session,
            "talker",
            r#"function update(scene_id, entity_id) print("hello from lua", 42, nil) end"#,
        );
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        assert!(console_contains("hello from lua\t42\tnil"));
    }

    #[test]
    fn test_time_globals_and_lenient_input_names() {
        let mut session = setup("time_input");
        add_scripted_entity(
            &session,
            "reader",
            r#"
            function update(scene_id, entity_id)
                script_state.state.dt = delta_time
                script_state.state.t = accumulated_time
                script_state.state.space = is_key_pressed("space")
                script_state.state.mouse = is_mouse_pressed("MouseLeft")
                script_state.state.stopped = stop_sound(nil) == nil and not is_sound_playing(nil)
            end
            "#,
        );
        session.lua.update_global_time(0.25).unwrap();
        session.lua.update_global_time(0.5).unwrap();
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();

        assert_eq!(state::<f64>(&session, "dt"), 0.5);
        assert_eq!(state::<f64>(&session, "t"), 0.75);
        assert!(!state::<bool>(&session, "space"));
        assert!(!state::<bool>(&session, "mouse"));
        assert!(
            state::<bool>(&session, "stopped"),
            "nil play ids are accepted"
        );
    }

    #[test]
    fn test_sound_volume_and_looping_bindings() {
        use crate::common::{TONE_PEAK, assert_level, level, offline_audio, render, write_tone};

        let (engine, mut output) = offline_audio();
        let session = setup_with_audio("sound_options", engine);
        let lua = session.lua.lua();
        let tone_file = write_tone(0.1);
        let tone = tone_file.to_string_lossy().into_owned();
        lua.globals().set("TONE", tone).unwrap();

        lua.load("MUSIC = play_sound(TONE, {loop = true, volume = 0.5})")
            .exec()
            .unwrap();
        assert_level(level(&mut output), 0.5 * TONE_PEAK);

        // Looping: still playing long after the 0.1 s file ended
        render(&mut output, 0.5);
        session.audio.borrow_mut().update();
        let playing: bool = lua.load("return is_sound_playing(MUSIC)").eval().unwrap();
        assert!(playing);

        lua.load("set_sound_volume(MUSIC, 0.2); set_master_volume(0.5)")
            .exec()
            .unwrap();
        assert_level(level(&mut output), 0.1 * TONE_PEAK);

        // Bad options are errors, not silently ignored
        let (typo_ok, typo_error, negative_ok, nan_ok): (bool, String, bool, bool) = lua
            .load(
                r#"
                local typo_ok, typo_error = pcall(play_sound, TONE, {looping = true})
                local negative_ok = pcall(play_sound, TONE, {volume = -1})
                local nan_ok = pcall(set_master_volume, 0/0)
                return typo_ok, tostring(typo_error), negative_ok, nan_ok
                "#,
            )
            .eval()
            .unwrap();
        assert!(
            !typo_ok && typo_error.contains("unknown option 'looping'"),
            "{}",
            typo_error
        );
        assert!(!negative_ok && !nan_ok);

        // nil play ids (sounds that couldn't play) are accepted
        let playing: bool = lua
            .load(
                "stop_sound(MUSIC); stop_sound(nil); set_sound_volume(nil, 1)
                 return is_sound_playing(MUSIC)",
            )
            .eval()
            .unwrap();
        assert!(!playing);
        assert!(level(&mut output) < 1e-6);
    }

    #[test]
    fn test_fade_music_and_group_bindings() {
        use crate::common::{TONE_PEAK, assert_level, level, offline_audio, render, write_tone};

        let (engine, mut output) = offline_audio();
        let session = setup_with_audio("music", engine);
        let lua = session.lua.lua();
        let (first, second) = (write_tone(0.3), write_tone(0.4));
        let globals = lua.globals();
        globals
            .set("FIRST", first.to_string_lossy().into_owned())
            .unwrap();
        globals
            .set("SECOND", second.to_string_lossy().into_owned())
            .unwrap();

        // Music, crossfaded, in its group
        lua.load("A = play_music(FIRST); set_group_volume('music', 0.5)")
            .exec()
            .unwrap();
        assert_level(level(&mut output), 0.5 * TONE_PEAK);
        let same: bool = lua
            .load("return play_music(FIRST, {volume = 1}) == A")
            .eval()
            .unwrap();
        assert!(same, "the same track plays on");
        lua.load("B = play_music(SECOND, {crossfade = 0.2, loop = true})")
            .exec()
            .unwrap();
        render(&mut output, 0.3);
        session.audio.borrow_mut().update();
        let (a_playing, b_playing, group): (bool, bool, f32) = lua
            .load("return is_sound_playing(A), is_sound_playing(B), get_group_volume('music')")
            .eval()
            .unwrap();
        assert!(!a_playing && b_playing);
        assert_eq!(group, 0.5);
        assert_level(level(&mut output), 0.5 * TONE_PEAK);
        lua.load("stop_music(0.1)").exec().unwrap();
        render(&mut output, 0.2);
        assert!(level(&mut output) < 1e-6);

        // A sound faded in, down, and out
        lua.load("S = play_sound(FIRST, {loop = true, fade_in = 0.1, group = 'ui'})")
            .exec()
            .unwrap();
        render(&mut output, 0.1);
        assert_level(level(&mut output), TONE_PEAK);
        lua.load("fade_sound(S, 0.25, 0.05)").exec().unwrap();
        render(&mut output, 0.05);
        assert_level(level(&mut output), 0.25 * TONE_PEAK);
        lua.load("stop_sound(S, 0.05); fade_sound(nil, 1, 1)")
            .exec()
            .unwrap();
        render(&mut output, 0.05);
        assert!(level(&mut output) < 1e-6);

        // Mistakes are errors
        for (code, expected) in [
            ("play_music(FIRST, {fade = 1})", "unknown option 'fade'"),
            ("play_music(FIRST, {crossfade = -1})", "seconds must be"),
            ("play_sound(FIRST, {group = ''})", "needs a name"),
            (
                "play_sound(FIRST, {fade_in = 'slow'})",
                "fade_in must be a number",
            ),
            ("set_group_volume('music', -1)", "volume must be"),
            ("fade_sound(S, 1, -1)", "seconds must be"),
            ("stop_music(-1)", "seconds must be"),
        ] {
            let error: String = lua
                .load(format!(
                    "return tostring(select(2, pcall(function() {} end)))",
                    code
                ))
                .eval()
                .unwrap();
            assert!(error.contains(expected), "{}: {}", code, error);
        }
    }

    #[test]
    fn test_draw_text_collects_one_frame_of_text() {
        use rust_2d_game_engine::render::{HudText, TextAlign};

        let mut session = setup("draw_text");
        add_scripted_entity(
            &session,
            "hud",
            r##"
            function update(scene_id, entity_id)
                local frame = (script_state.state.frame or 0) + 1
                script_state.state.frame = frame
                if frame == 1 then
                    draw_text("Score: " .. 3, 10, 20, {size = 32, color = "#ff000080", align = "center"})
                    draw_text(42, 0, 0)
                end
            end
            "##,
        );

        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        {
            let texts = session.lua.hud_texts();
            assert_eq!(texts.len(), 2);
            assert_eq!(
                texts[0],
                HudText {
                    text: "Score: 3".to_string(),
                    position: (10.0, 20.0),
                    size: 32.0,
                    color: egui::Color32::from_rgba_unmultiplied(255, 0, 0, 128),
                    align: TextAlign::Center,
                    font: None,
                }
            );
            assert_eq!(texts[1].text, "42", "numbers are converted");
            assert_eq!(texts[1].size, 24.0);
            assert_eq!(texts[1].color, egui::Color32::WHITE);
        }

        // Immediate mode: the next frame starts with no text
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        assert!(session.lua.hud_texts().is_empty());

        // Mistakes are errors, not silently ignored
        let failures: Vec<bool> = session
            .lua
            .lua()
            .load(
                r##"
                return {
                    (pcall(draw_text, "x", 0, 0, {colour = "#ffffff"})),
                    (pcall(draw_text, "x", 0, 0, {color = "red"})),
                    (pcall(draw_text, "x", 0, 0, {size = 0})),
                    (pcall(draw_text, "x", 0, 0, {align = "middle"})),
                    (pcall(draw_text, "x", 0/0, 0)),
                }
                "##,
            )
            .eval()
            .unwrap();
        assert_eq!(failures, vec![false; 5]);
        assert!(session.lua.hud_texts().is_empty());
    }

    #[test]
    fn test_play_animation_binding() {
        use rust_2d_game_engine::scene::AttributeValue;

        let session = setup("play_animation");
        let runner = session
            .scene_manager
            .borrow_mut()
            .get_scene_mut(session.scene_id)
            .unwrap()
            .create_entity("runner")
            .unwrap();
        let lua = session.lua.lua();
        lua.globals()
            .set("SCENE", session.scene_id.to_string())
            .unwrap();
        lua.globals().set("RUNNER", runner.to_string()).unwrap();
        let value = |name: &str| {
            let manager = session.scene_manager.borrow();
            let entity = manager
                .get_scene(session.scene_id)
                .unwrap()
                .get_entity(runner)
                .unwrap();
            entity
                .get_attribute_by_name(name)
                .ok()
                .map(|attr| attr.value.clone())
        };
        let set_time = |time: f32| {
            session
                .scene_manager
                .borrow_mut()
                .get_scene_mut(session.scene_id)
                .unwrap()
                .get_entity_mut(runner)
                .unwrap()
                .set_or_create_attribute("animation_time", AttributeValue::Float(time))
                .unwrap();
        };

        lua.load(r#"play_animation(SCENE, RUNNER, "0-3", {fps = 12})"#)
            .exec()
            .unwrap();
        assert_eq!(
            value("animation"),
            Some(AttributeValue::String("0-3".into()))
        );
        assert_eq!(value("animation_fps"), Some(AttributeValue::Float(12.0)));
        assert_eq!(value("animation_time"), Some(AttributeValue::Float(0.0)));
        assert_eq!(value("animation_loop"), None, "only given options are set");

        // Playing the current animation again keeps it running...
        set_time(0.3);
        lua.load(r#"play_animation(SCENE, RUNNER, "0-3")"#)
            .exec()
            .unwrap();
        assert_eq!(value("animation_time"), Some(AttributeValue::Float(0.3)));
        // ...unless asked to start over, or the frames change
        lua.load(r#"play_animation(SCENE, RUNNER, "0-3", {restart = true})"#)
            .exec()
            .unwrap();
        assert_eq!(value("animation_time"), Some(AttributeValue::Float(0.0)));
        set_time(0.3);
        lua.load(r#"play_animation(SCENE, RUNNER, "4-7", {loop = false})"#)
            .exec()
            .unwrap();
        assert_eq!(value("animation_time"), Some(AttributeValue::Float(0.0)));
        assert_eq!(
            value("animation_loop"),
            Some(AttributeValue::Boolean(false))
        );

        // Mistakes are errors
        let failures: Vec<bool> = lua
            .load(
                r#"
                return {
                    (pcall(play_animation, SCENE, RUNNER, "run")),
                    (pcall(play_animation, SCENE, RUNNER, "0-3", {speed = 2})),
                    (pcall(play_animation, SCENE, RUNNER, "0-3", {fps = 0})),
                    (pcall(play_animation, SCENE, RUNNER, "0-3", {loop = "yes"})),
                }
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(failures, vec![false; 4]);
        assert_eq!(
            value("animation"),
            Some(AttributeValue::String("4-7".into()))
        );

        // With an atlas, its tags play by name
        let dir = tempfile::tempdir().unwrap();
        let atlas = dir.path().join("runner.json");
        std::fs::write(
            &atlas,
            r#"{"frames": [{"frame": {"x": 0, "y": 0, "w": 8, "h": 8}}, {"frame": {"x": 8, "y": 0, "w": 8, "h": 8}}],
                "meta": {"image": "runner.png", "frameTags": [{"name": "run", "from": 0, "to": 1}]}}"#,
        )
        .unwrap();
        session
            .scene_manager
            .borrow_mut()
            .get_scene_mut(session.scene_id)
            .unwrap()
            .get_entity_mut(runner)
            .unwrap()
            .set_or_create_attribute(
                "atlas",
                AttributeValue::String(atlas.to_string_lossy().into_owned()),
            )
            .unwrap();
        lua.load(r#"play_animation(SCENE, RUNNER, "run")"#)
            .exec()
            .unwrap();
        assert_eq!(
            value("animation"),
            Some(AttributeValue::String("run".into()))
        );
        let error = lua
            .load(r#"play_animation(SCENE, RUNNER, "fly")"#)
            .exec()
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("nor a tag of the entity's atlas"),
            "{}",
            error
        );
    }

    /// A physical entity with an explicit collider size, top-left at `x`/`y`.
    fn sized_body(
        session: &TestSession,
        name: &str,
        top_left: (f32, f32),
        size: (f32, f32),
        movable: bool,
        sensor: bool,
    ) -> uuid::Uuid {
        use rust_2d_game_engine::scene::{AttributeValue, PhysicsProperties};

        let mut manager = session.scene_manager.borrow_mut();
        let scene = manager.get_scene_mut(session.scene_id).unwrap();
        let id = scene
            .create_physical_entity(
                name,
                (top_left.0, top_left.1, 0.0),
                PhysicsProperties {
                    is_movable: movable,
                    affected_by_gravity: movable,
                    has_collision: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let entity = scene.get_entity_mut(id).unwrap();
        for (attribute, value) in [
            ("collider_width", AttributeValue::Float(size.0)),
            ("collider_height", AttributeValue::Float(size.1)),
            ("is_sensor", AttributeValue::Boolean(sensor)),
        ] {
            entity.set_or_create_attribute(attribute, value).unwrap();
        }
        session.physics.borrow_mut().add_entity(entity);
        id
    }

    /// One frame the way the runtime runs it: scripts, a physics step, then
    /// the collision hooks.
    fn run_frame(session: &mut TestSession) {
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            session.physics.borrow_mut().step(scene);
        }
        session
            .lua
            .dispatch_collision_events(session.scene_id)
            .unwrap();
    }

    #[test]
    fn test_on_collision_end_fires_when_contacts_end() {
        let mut session = setup("on_collision_end_hook");
        // A box falls through a trigger zone, then onto a coin it collects
        sized_body(&session, "zone", (0.0, 50.0), (100.0, 20.0), false, true);
        let coin = sized_body(&session, "coin", (40.0, 120.0), (10.0, 10.0), false, true);
        let falling = sized_body(&session, "box", (40.0, 0.0), (10.0, 10.0), true, false);

        let script_path = session.script_dir.join("box.lua");
        std::fs::write(
            &script_path,
            r#"
            function init(scene_id, entity_id)
                script_state.state.events = {}
            end

            function on_collision(scene_id, entity_id, other_id)
                local name = get_entity_name(scene_id, other_id)
                table.insert(script_state.state.events, "enter " .. name)
                if name == "coin" then
                    remove_entity(scene_id, other_id)
                end
            end

            function on_collision_end(scene_id, entity_id, other_id)
                -- The coin is gone by now: its name is nil
                local name = get_entity_name(scene_id, other_id) or other_id
                table.insert(script_state.state.events, "exit " .. name)
            end
            "#,
        )
        .unwrap();
        session
            .scene_manager
            .borrow_mut()
            .get_scene_mut(session.scene_id)
            .unwrap()
            .get_entity_mut(falling)
            .unwrap()
            .set_script(script_path)
            .unwrap();

        for _ in 0..240 {
            run_frame(&mut session);
        }

        let events: Vec<String> = session
            .lua
            .lua()
            .load("return script_state.state.events")
            .eval()
            .unwrap();
        assert_eq!(
            events,
            vec![
                "enter zone".to_string(),
                "exit zone".to_string(),
                "enter coin".to_string(),
                format!("exit {}", coin),
            ]
        );
    }

    #[test]
    fn test_raycast_binding() {
        let mut session = setup("raycast_binding");
        let floor = sized_body(&session, "floor", (0.0, 100.0), (200.0, 20.0), false, false);
        let player = sized_body(&session, "player", (45.0, 0.0), (10.0, 10.0), false, false);
        // Queries see the colliders that existed at the last physics step
        run_frame(&mut session);

        let lua = session.lua.lua();
        lua.globals().set("PLAYER", player.to_string()).unwrap();
        let (id, x, y, distance, normal): (String, f32, f32, f32, (f32, f32)) = lua
            .load(
                r#"
                local hit = raycast(50, 5, 50, 500, PLAYER)
                return hit.id, hit.x, hit.y, hit.distance, {hit.normal_x, hit.normal_y}
                "#,
            )
            .eval()
            .map(
                |(id, x, y, distance, normal): (String, f32, f32, f32, Vec<f32>)| {
                    (id, x, y, distance, (normal[0], normal[1]))
                },
            )
            .unwrap();
        // The floor's top: its normal points up
        assert!(
            normal.0.abs() < 1e-4 && (normal.1 + 1.0).abs() < 1e-4,
            "{:?}",
            normal
        );
        assert_eq!(id, floor.to_string());
        assert!(
            (x - 50.0).abs() < 0.01 && (y - 100.0).abs() < 0.01,
            "({}, {})",
            x,
            y
        );
        assert!((distance - 95.0).abs() < 0.01, "{}", distance);

        let (short, starts_inside, bad_id): (bool, String, bool) = lua
            .load(
                r#"
                return raycast(50, 5, 50, 90, PLAYER) == nil,
                    raycast(50, 5, 50, 500).id,
                    (pcall(raycast, 50, 5, 50, 500, "not an id"))
                "#,
            )
            .eval()
            .unwrap();
        assert!(short, "the floor is out of reach");
        assert_eq!(starts_inside, player.to_string(), "without exclude");
        assert!(!bad_id, "an invalid id is an error");
    }

    #[test]
    fn test_set_gravity_scale_binding() {
        let mut session = setup("gravity_scale_binding");
        session.physics.borrow_mut().set_gravity(0.0, 1500.0);
        let body = sized_body(&session, "box", (0.0, 0.0), (10.0, 10.0), true, false);
        run_frame(&mut session);
        let lua = session.lua.lua();
        lua.globals().set("BOX", body.to_string()).unwrap();
        let y = |session: &TestSession| {
            let manager = session.scene_manager.borrow();
            manager
                .get_scene(session.scene_id)
                .unwrap()
                .get_entity(body)
                .unwrap()
                .get_y()
        };
        let (has_body, stranger): (bool, bool) = lua
            .load(
                r#"
                set_velocity(BOX, 0, 0)
                return set_gravity_scale(BOX, 0),
                    set_gravity_scale("00000000-0000-0000-0000-000000000001", 0)
                "#,
            )
            .eval()
            .unwrap();
        assert!(has_body && !stranger);
        let before = y(&session);
        for _ in 0..30 {
            run_frame(&mut session);
        }
        assert_eq!(y(&session), before, "weightless");
        let lua = session.lua.lua();
        lua.load("set_gravity_scale(BOX, 1)").exec().unwrap();
        assert!(
            lua.load("set_gravity_scale(BOX, 0 / 0)").exec().is_err(),
            "not a number"
        );
        for _ in 0..30 {
            run_frame(&mut session);
        }
        assert!(
            y(&session) > before + 50.0,
            "falls again: y = {}",
            y(&session)
        );
    }

    #[test]
    fn test_change_scene_and_find_entity_bindings() {
        let session = setup("change_scene");
        let (level, first_enemy) = {
            let mut manager = session.scene_manager.borrow_mut();
            let level = manager.create_scene("level 2").unwrap();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let first_enemy = scene.create_entity("enemy").unwrap();
            scene.create_entity("enemy").unwrap();
            (level, first_enemy)
        };
        let lua = session.lua.lua();
        let globals = lua.globals();
        globals.set("SCENE", session.scene_id.to_string()).unwrap();
        globals.set("LEVEL", level.to_string()).unwrap();

        assert_eq!(session.lua.take_scene_change_request(), None);
        lua.load(r#"change_scene("level 2")"#).exec().unwrap();
        let change = session.lua.take_scene_change_request().unwrap();
        assert_eq!(change.scene, level, "by name");
        assert_eq!(change.transition, None, "a cut");
        assert_eq!(session.lua.take_scene_change_request(), None, "taken once");

        // By id, and the last request wins
        lua.load("change_scene(LEVEL) change_scene(SCENE)")
            .exec()
            .unwrap();
        assert_eq!(
            session
                .lua
                .take_scene_change_request()
                .map(|change| change.scene),
            Some(session.scene_id)
        );

        // With a transition: a fade by default, or as the options say
        use rust_2d_game_engine::render::{Transition, TransitionKind};
        lua.load(r#"change_scene("level 2", {})"#).exec().unwrap();
        let change = session.lua.take_scene_change_request().unwrap();
        assert_eq!(change.transition, Some(Transition::fade(0.5)));
        lua.load(r##"change_scene("level 2", {transition = "wipe_up", seconds = 2, color = "#ff000080"})"##)
            .exec()
            .unwrap();
        let change = session.lua.take_scene_change_request().unwrap();
        assert_eq!(
            change.transition,
            Some(Transition {
                kind: TransitionKind::WipeUp,
                seconds: 2.0,
                color: egui::Color32::from_rgba_unmultiplied(255, 0, 0, 128),
            })
        );
        lua.load(r#"change_scene("level 2", {seconds = 0})"#)
            .exec()
            .unwrap();
        let change = session.lua.take_scene_change_request().unwrap();
        assert_eq!(change.transition, None, "no time: a cut");
        for (options, expected) in [
            (r#"{transition = "spin"}"#, "unknown transition 'spin'"),
            (r#"{seconds = -1}"#, "at least 0"),
            (r#"{color = "red"}"#, "change_scene"),
            (r#"{speed = 2}"#, "unknown or invalid option 'speed'"),
        ] {
            let error: String = lua
                .load(format!(
                    r#"return tostring(select(2, pcall(change_scene, "level 2", {})))"#,
                    options
                ))
                .eval()
                .unwrap();
            assert!(error.contains(expected), "{}: {}", options, error);
        }
        assert_eq!(session.lua.take_scene_change_request(), None);

        let unknown: bool = lua
            .load(r#"return (pcall(change_scene, "level 3"))"#)
            .eval()
            .unwrap();
        assert!(!unknown, "an unknown scene is an error");
        assert_eq!(session.lua.take_scene_change_request(), None);

        // find_entity: the first entity with the name, or nil
        let (enemy, missing, bad_scene): (String, Option<String>, bool) = lua
            .load(
                r#"
                return find_entity(SCENE, "enemy"),
                    find_entity(SCENE, "boss"),
                    (pcall(find_entity, "00000000-0000-0000-0000-000000000000", "enemy"))
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(enemy, first_enemy.to_string());
        assert_eq!(missing, None);
        assert!(!bad_scene, "an unknown scene is an error");
    }

    #[test]
    fn test_spawn_copies_templates_as_they_were_at_the_start() {
        use rust_2d_game_engine::scene::{AttributeValue, PhysicsProperties};

        let script_dir_guard = super::common::temp_folder("rust2d_spawn_");
        let script_dir = script_dir_guard.path();
        let bullet_script = script_dir.join("bullet.lua");
        std::fs::write(
            &bullet_script,
            r#"
            function init(scene_id, entity_id)
                script_state.state.bullet_inits = (script_state.state.bullet_inits or 0) + 1
            end
            "#,
        )
        .unwrap();

        // A "prefabs" scene that never plays holds the templates; the
        // playing scene has an "enemy" of its own
        let mut ids = None;
        let mut session = setup_with_scenes("spawn", AudioEngine::new(), |manager, scene_id| {
            let prefabs = manager.create_scene("prefabs").unwrap();
            let scene = manager.get_scene_mut(prefabs).unwrap();
            let bullet = scene
                .create_physical_entity(
                    "bullet",
                    (0.0, 0.0, 0.0),
                    PhysicsProperties {
                        is_movable: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            let entity = scene.get_entity_mut(bullet).unwrap();
            for (name, value) in [
                ("damage", AttributeValue::Integer(3)),
                ("position", AttributeValue::Vector2(0.0, 0.0)),
            ] {
                entity.set_or_create_attribute(name, value).unwrap();
            }
            entity.set_script(bullet_script.clone()).unwrap();
            scene.create_entity("enemy").unwrap();

            let scene = manager.get_scene_mut(scene_id).unwrap();
            let local_enemy = scene.create_entity("enemy").unwrap();
            scene
                .get_entity_mut(local_enemy)
                .unwrap()
                .set_or_create_attribute("local", AttributeValue::Boolean(true))
                .unwrap();
            ids = Some((prefabs, bullet));
        });
        let (prefabs, template) = ids.unwrap();

        // The templates change once the game runs: spawn doesn't care
        session
            .scene_manager
            .borrow_mut()
            .get_scene_mut(prefabs)
            .unwrap()
            .delete_entity(template)
            .unwrap();

        let lua = session.lua.lua();
        lua.globals()
            .set("SCENE", session.scene_id.to_string())
            .unwrap();
        lua.globals().set("PREFABS", prefabs.to_string()).unwrap();
        let spawned: Vec<String> = lua
            .load(
                r#"
                return {
                    spawn(SCENE, "prefabs/bullet", 10, 20),
                    spawn(SCENE, "bullet", 30, 40),       -- found in another scene
                    spawn(SCENE, "enemy", 0, 0),          -- this scene's first
                    spawn(SCENE, "prefabs/enemy", 0, 0),
                    spawn(PREFABS, "bullet", 5, 5),       -- a scene that isn't playing
                }
                "#,
            )
            .eval()
            .unwrap();
        let ids: Vec<uuid::Uuid> = spawned.iter().map(|id| id.parse().unwrap()).collect();
        assert!(!ids.contains(&template), "copies get new ids");

        {
            let manager = session.scene_manager.borrow();
            let scene = manager.get_scene(session.scene_id).unwrap();
            let physics = session.physics.borrow();
            for (id, position) in [(ids[0], (10.0, 20.0)), (ids[1], (30.0, 40.0))] {
                let bullet = scene.get_entity(id).unwrap();
                assert_eq!(bullet.name, "bullet");
                assert_eq!((bullet.get_x(), bullet.get_y()), position);
                assert_eq!(bullet.get_vector2("position"), Some(position));
                assert_eq!(bullet.get_float("damage"), Some(3.0));
                assert_eq!(bullet.scripts, std::slice::from_ref(&bullet_script));
                assert!(
                    physics.has_rigid_body(id),
                    "copies in the playing scene get a body"
                );
            }
            assert_eq!(
                scene.get_entity(ids[2]).unwrap().get_bool("local"),
                Some(true)
            );
            assert_eq!(scene.get_entity(ids[3]).unwrap().get_bool("local"), None);

            let elsewhere = manager
                .get_scene(prefabs)
                .unwrap()
                .get_entity(ids[4])
                .unwrap();
            assert_eq!(elsewhere.name, "bullet");
            assert!(!physics.has_rigid_body(ids[4]));
        }

        // Copies run their scripts like any entity
        session.lua.run_scripts_for_scene(session.scene_id).unwrap();
        let inits: i64 = session
            .lua
            .lua()
            .load("return script_state.state.bullet_inits")
            .eval()
            .unwrap();
        assert_eq!(inits, 2);

        let failures: Vec<bool> = session
            .lua
            .lua()
            .load(
                r#"
                return {
                    (pcall(spawn, SCENE, "prefabs/boss", 0, 0)),
                    (pcall(spawn, SCENE, "bullet", 0/0, 0)),
                    (pcall(spawn, "00000000-0000-0000-0000-000000000000", "bullet", 0, 0)),
                }
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(failures, vec![false; 3]);
    }

    #[test]
    fn test_input_bindings_for_presses_releases_and_the_pointer() {
        use egui::{Event, Key, Modifiers, PointerButton, pos2};

        let session = setup("input_bindings");
        // One frame in which Space was tapped and the left button clicked
        let key = |pressed| Event::Key {
            key: Key::Space,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let click = |pressed| Event::PointerButton {
            pos: pos2(5.0, 5.0),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![key(true), key(false), click(true), click(false)],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            ui.ctx()
                .input(|i| session.input.borrow_mut().handle_input(i));
        });
        output.textures_delta.clear();
        // Where the runtime maps the pointer to
        session
            .input
            .borrow_mut()
            .set_game_pointer((120.0, -40.5), (60.0, 20.0));

        let result: (bool, bool, bool, bool, bool, bool, f32, f32, f32, f32) = session
            .lua
            .lua()
            .load(
                r#"
                local world, screen = get_mouse_position(), get_mouse_screen_position()
                return is_key_just_pressed("Space"), is_key_just_released("space"),
                    is_key_pressed("Space"), is_mouse_just_pressed("left"),
                    is_mouse_just_released("MouseLeft"), is_mouse_pressed("left"),
                    world.x, world.y, screen.x, screen.y
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(
            result,
            (
                true, true, false, true, true, false, 120.0, -40.5, 60.0, 20.0
            )
        );

        let failures: Vec<bool> = session
            .lua
            .lua()
            .load(
                r#"
                return {
                    (pcall(is_key_just_released, "NoSuchKey")),
                    (pcall(is_mouse_just_pressed, "thumb")),
                    (pcall(is_mouse_just_released, "thumb")),
                }
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(failures, vec![false; 3]);
    }

    /// Restart the session with save data kept in `path`.
    fn restart_with_save_file(session: &mut TestSession, path: &std::path::Path) {
        use rust_2d_game_engine::save::SaveData;

        session
            .lua
            .set_save_data(Rc::new(RefCell::new(SaveData::open(path.to_path_buf()))));
        session
            .lua
            .start_session(
                Rc::clone(&session.scene_manager),
                Rc::clone(&session.physics),
                Rc::clone(&session.input),
                Rc::clone(&session.audio),
            )
            .unwrap();
    }

    #[test]
    fn test_save_and_load_data_bindings() {
        let mut session = setup("save_data");
        let path = session.script_dir.join("saves").join("save.json");
        restart_with_save_file(&mut session, &path);

        let checks: Vec<bool> = session
            .lua
            .lua()
            .load(
                r#"
                local saved = save_data("best", 12)
                save_data("ratio", 0.5)
                save_data("name", "ada")
                save_data("flags", {music = true, level = 3})
                save_data("times", {3.5, 4, 5})
                save_data("gone", "soon")
                save_data("gone", nil)
                local flags, times = load_data("flags"), load_data("times")
                return {
                    saved,
                    math.type(load_data("best")) == "integer" and load_data("best") == 12,
                    load_data("ratio") == 0.5,
                    load_data("name") == "ada",
                    flags.music == true and flags.level == 3,
                    #times == 3 and times[1] == 3.5 and math.type(times[2]) == "integer",
                    load_data("gone") == nil,
                    load_data("missing") == nil,
                }
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(checks, vec![true; 8]);
        assert!(path.is_file(), "written to disk");

        let failures: Vec<bool> = session
            .lua
            .lua()
            .load(
                r#"
                local cycle = {}
                cycle.again = cycle
                return {
                    (pcall(save_data, "f", print)),
                    (pcall(save_data, "nan", 0/0)),
                    (pcall(save_data, "inf", math.huge)),
                    (pcall(save_data, "mixed", {1, 2, x = 3})),
                    (pcall(save_data, "sparse", {[1] = 1, [3] = 3})),
                    (pcall(save_data, "cycle", cycle)),
                }
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(failures, vec![false; 6]);

        // A later run of the game finds what was saved
        restart_with_save_file(&mut session, &path);
        let best: i64 = session
            .lua
            .lua()
            .load(r#"return load_data("best")"#)
            .eval()
            .unwrap();
        assert_eq!(best, 12);
    }

    #[test]
    fn test_find_path_goes_around_walls() {
        use rust_2d_game_engine::scene::{AttributeValue, TileCollision, Tilemap};

        let mut session = setup("find_path");
        // A tilemap at (100, 0), 16 px tiles: a room six by four of
        // passable grass (2), a solid wall (1) down column 3 but its
        // bottom row
        let map_id = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let id = scene.create_entity("map").unwrap();
            let mut map = Tilemap::new("tiles.png".into(), (16, 16));
            for column in 0..6 {
                for row in 0..4 {
                    let tile = if column == 3 && row < 3 { 1 } else { 2 };
                    map.set(column, row, Some(tile)).unwrap();
                }
            }
            map.set_tile_collision(2, TileCollision::Passable);
            let entity = scene.get_entity_mut(id).unwrap();
            entity.set_position(100.0, 0.0, 0.0).unwrap();
            entity.tilemap = Some(Box::new(map));
            id
        };
        // A wall body at x 64 to 96, from y -64 to 64 (cells of 32: column
        // 2, rows -2 to 1; the grid has no edges, so the shortest way goes
        // under it), and a sensor (a coin) where another way goes
        let wall = sized_body(&session, "wall", (64.0, -64.0), (32.0, 128.0), false, false);
        sized_body(&session, "coin", (100.0, 300.0), (32.0, 32.0), false, true);
        // Queries see the bodies once physics has stepped, as in a game
        run_frame(&mut session);
        let lua = session.lua.lua();
        let globals = lua.globals();
        globals.set("SCENE", session.scene_id.to_string()).unwrap();
        globals.set("MAP", map_id.to_string()).unwrap();
        globals.set("WALL", wall.to_string()).unwrap();

        let results: String = lua
            .load(
                r#"
                local function show(path)
                    if not path then return "nil" end
                    local parts = {}
                    for _, point in ipairs(path) do
                        parts[#parts + 1] = string.format("%g,%g", point.x, point.y)
                    end
                    return table.concat(parts, " ")
                end
                -- On the tilemap, four ways: down to the gap and up again
                local way = find_path(SCENE, 108, 8, 188, 8, {tilemap = MAP, diagonal = false})
                local blocked = false
                for _, point in ipairs(way) do
                    if point.x == 156 and point.y < 56 then blocked = true end
                end
                -- Only where it turns: straight runs between them
                local corners = find_path(SCENE, 108, 8, 188, 8, {tilemap = MAP, diagonal = false, corners = true})
                local straight = true
                for i = 2, #corners do
                    local a, b = corners[i - 1], corners[i]
                    if a.x ~= b.x and a.y ~= b.y then straight = false end
                end
                return table.concat({
                    #way, show({way[1], way[#way]}), tostring(blocked),
                    tostring(#corners < #way and straight),
                    show({corners[1], corners[#corners]}),
                    show(find_path(SCENE, 108, 8, 300, 8, {tilemap = MAP})),
                    -- Among colliders: around the wall body, or through it
                    -- when ignored; sensors don't block
                    #find_path(SCENE, 16, 16, 176, 16),
                    #find_path(SCENE, 16, 16, 176, 16, {ignore = WALL}),
                    #find_path(SCENE, 16, 316, 176, 316, {diagonal = false}),
                    show(find_path(SCENE, 16, 16, 80, 16)),
                }, " | ")
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(
            results, "12 | 108,8 188,8 | false | true | 108,8 188,8 | nil | 7 | 6 | 6 | nil",
            "{}",
            results
        );

        // Wrong options are errors
        for (code, problem) in [
            (
                "find_path(SCENE, 0, 0, 1, 1, {cel = 8})",
                "unknown option 'cel'",
            ),
            ("find_path(SCENE, 0, 0, 1, 1, {cell = 0})", "at least 1"),
            (
                "find_path(SCENE, 0, 0, 1, 1, {tilemap = WALL})",
                "isn't a tilemap",
            ),
            ("find_path(SCENE, 0, 0, 1, 1, {ignore = 3})", "entity id"),
            ("find_path(SCENE, 0/0, 0, 1, 1)", "numbers"),
        ] {
            let error = lua.load(code).exec().unwrap_err().to_string();
            assert!(error.contains(problem), "{}: {}", code, error);
        }
        let _ = AttributeValue::Boolean(true);
    }

    #[test]
    fn test_tilemap_bindings() {
        use rust_2d_game_engine::scene::{PhysicsProperties, Tilemap};

        let session = setup("tilemap_bindings");
        // A solid row of ten tiles at y = 200, and an entity without tiles
        let (ground, plain) = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let ground = scene
                .create_physical_entity("ground", (100.0, 200.0, 0.0), PhysicsProperties::default())
                .unwrap();
            let mut map = Tilemap::new("tiles.png".into(), (16, 16));
            for column in 0..10 {
                map.set(column, 0, Some(1)).unwrap();
            }
            let entity = scene.get_entity_mut(ground).unwrap();
            entity.tilemap = Some(Box::new(map));
            session.physics.borrow_mut().add_entity(entity);
            (ground, scene.create_entity("plain").unwrap())
        };
        let lua = session.lua.lua();
        let globals = lua.globals();
        globals.set("SCENE", session.scene_id.to_string()).unwrap();
        globals.set("GROUND", ground.to_string()).unwrap();
        globals.set("PLAIN", plain.to_string()).unwrap();

        let results: String = lua
            .load(
                r##"
                local function show(...)
                    local shown = {}
                    for i = 1, select("#", ...) do
                        shown[i] = tostring((select(i, ...)))
                    end
                    return table.concat(shown, " ")
                end
                local column, row = get_tile_cell(SCENE, GROUND, 140, 205)
                return show(column, row,
                    get_tile(SCENE, GROUND, 2, 0), get_tile(SCENE, GROUND, 2, 1),
                    set_tile(SCENE, GROUND, 2, 0, nil), set_tile(SCENE, GROUND, 2, 0, nil),
                    get_tile(SCENE, GROUND, 2, 0),
                    set_tile(SCENE, GROUND, 4, -1, 7), get_tile(SCENE, GROUND, 4, -1))
                "##,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "2 0 1 nil true false nil true 7");

        // The collider follows: rays pass through the emptied cell
        {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            session.physics.borrow_mut().step(scene);
        }
        let physics = session.physics.borrow();
        assert!(
            physics
                .raycast((140.0, 210.0), (140.0, 600.0), None)
                .is_none()
        );
        let hit = physics
            .raycast((108.0, 150.0), (108.0, 600.0), None)
            .unwrap();
        assert_eq!(hit.entity_id, ground);
        drop(physics);

        let failures: Vec<bool> = lua
            .load(
                r#"
                return {
                    (pcall(get_tile, SCENE, PLAIN, 0, 0)),
                    (pcall(set_tile, SCENE, GROUND, 1.5, 0, 1)),
                    (pcall(set_tile, SCENE, GROUND, 0, 0, -1)),
                    (pcall(set_tile, SCENE, GROUND, 5000, 0, 1)),
                }
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(failures, vec![false; 4]);

        // Rectangles and paint buckets, and their colliders
        let results: String = lua
            .load(
                r#"
                local filled = fill_tiles(SCENE, GROUND, 0, 2, 3, 2, 5)
                local again = fill_tiles(SCENE, GROUND, 0, 2, 3, 2, 5)
                local none = fill_tiles(SCENE, GROUND, 0, 2, 0, 9, 5)
                local spread = flood_fill_tiles(SCENE, GROUND, 1, 3, 6)
                return table.concat({filled, again, none, spread,
                    get_tile(SCENE, GROUND, 2, 3), get_tile(SCENE, GROUND, 3, 3) or "nil"}, " ")
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "6 0 0 6 6 nil");
        {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            session.physics.borrow_mut().step(scene);
        }
        // Row 2 is at y = 232: a ray down between the rows hits it
        let hit = session
            .physics
            .borrow()
            .raycast((108.0, 220.0), (108.0, 600.0), None)
            .unwrap();
        assert!((hit.point.1 - 232.0).abs() < 0.01, "{:?}", hit.point);
        let cleared: usize = lua
            .load("return fill_tiles(SCENE, GROUND, 0, 2, 3, 2, nil)")
            .eval()
            .unwrap();
        assert_eq!(cleared, 6);
        let errors: Vec<String> = lua
            .load(
                r#"
                local function message(...) return tostring(select(2, pcall(...))) end
                return {
                    message(fill_tiles, SCENE, GROUND, 0, 0, -1, 1, 1),
                    message(fill_tiles, SCENE, GROUND, 0, 0, 2000, 1, 1),
                    message(fill_tiles, SCENE, GROUND, 2147483647, 0, 2, 1, 1),
                    message(flood_fill_tiles, SCENE, PLAIN, 0, 0, 1),
                }
                "#,
            )
            .eval()
            .unwrap();
        for (error, expected) in errors.iter().zip([
            "can't be negative",
            "more than 1024 columns",
            "past the last column",
            "has no tilemap",
        ]) {
            assert!(error.contains(expected), "{}", error);
        }
    }

    #[test]
    fn test_terrain_bindings() {
        use rust_2d_game_engine::scene::{PhysicsProperties, TerrainTile, TileNeighbors, Tilemap};

        let session = setup("terrain_bindings");
        // A solid tilemap at (100, 200) with a "dirt" terrain for strips:
        // tile 4 on its own, 2 and 3 the left and right ends, 1 between
        let ground = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let ground = scene
                .create_physical_entity("ground", (100.0, 200.0, 0.0), PhysicsProperties::default())
                .unwrap();
            let mut map = Tilemap::new("tiles.png".into(), (16, 16));
            let dirt = map.add_terrain("dirt").unwrap();
            let (left, right) = (TileNeighbors::LEFT, TileNeighbors::RIGHT);
            for (tile, neighbors) in [
                (1, left.with(right)),
                (2, right),
                (3, left),
                (4, TileNeighbors::NONE),
            ] {
                map.set_terrain_tile(dirt, tile, Some(TerrainTile::Fits(neighbors)))
                    .unwrap();
            }
            map.add_terrain("sand").unwrap();
            let entity = scene.get_entity_mut(ground).unwrap();
            entity.tilemap = Some(Box::new(map));
            session.physics.borrow_mut().add_entity(entity);
            ground
        };
        let lua = session.lua.lua();
        let globals = lua.globals();
        globals.set("SCENE", session.scene_id.to_string()).unwrap();
        globals.set("GROUND", ground.to_string()).unwrap();

        let results: String = lua
            .load(
                r#"
                local function row()
                    local tiles = {}
                    for column = 0, 2 do
                        tiles[#tiles + 1] = tostring(get_tile(SCENE, GROUND, column, 0))
                    end
                    return table.concat(tiles, ",")
                end
                local shown = {}
                local function note(value) shown[#shown + 1] = tostring(value) end
                note(set_terrain(SCENE, GROUND, 0, 0, "dirt"))
                note(row())
                note(set_terrain(SCENE, GROUND, 1, 0, "dirt"))
                note(set_terrain(SCENE, GROUND, 2, 0, "dirt"))
                note(row())
                note(get_terrain(SCENE, GROUND, 1, 0))
                note(get_terrain(SCENE, GROUND, 5, 0))
                -- Dug out of the middle: both ends are on their own
                note(set_terrain(SCENE, GROUND, 1, 0, nil))
                note(row())
                note(set_terrain(SCENE, GROUND, 1, 0, nil))
                return table.concat(shown, " ")
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "1 4,nil,nil 2 2 2,1,3 dirt nil 3 4,nil,4 0");

        // The collider follows: rays pass through the dug cell
        {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            session.physics.borrow_mut().step(scene);
        }
        let physics = session.physics.borrow();
        assert!(
            physics
                .raycast((124.0, 150.0), (124.0, 600.0), None)
                .is_none()
        );
        assert!(
            physics
                .raycast((140.0, 150.0), (140.0, 600.0), None)
                .is_some()
        );
        drop(physics);

        let errors: Vec<String> = lua
            .load(
                r#"
                local function message(...) return tostring(select(2, pcall(...))) end
                return {
                    message(set_terrain, SCENE, GROUND, 0, 0, "lava"),
                    message(set_terrain, SCENE, GROUND, 0, 0, "sand"),
                    message(set_terrain, SCENE, GROUND, 5000, 0, "dirt"),
                    message(get_terrain, SCENE, SCENE, 0, 0),
                }
                "#,
            )
            .eval()
            .unwrap();
        for (error, expected) in errors.iter().zip([
            "no terrain \"lava\"",
            "no tiles to put in cells yet",
            "more than 1024 columns",
            "not found",
        ]) {
            assert!(error.contains(expected), "{}", error);
        }
    }

    #[test]
    fn test_joint_bindings() {
        use rust_2d_game_engine::scene::{AttributeValue, PhysicsProperties};

        let session = setup("joint_bindings");
        let (plank, ball, plain) = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let mut add = |name: &str, at: (f32, f32)| {
                let id = scene
                    .create_physical_entity(
                        name,
                        (at.0, at.1, 0.0),
                        PhysicsProperties {
                            is_movable: true,
                            has_collision: true,
                            ..Default::default()
                        },
                    )
                    .unwrap();
                let entity = scene.get_entity_mut(id).unwrap();
                for size in ["collider_width", "collider_height"] {
                    entity
                        .set_or_create_attribute(size, AttributeValue::Float(20.0))
                        .unwrap();
                }
                session.physics.borrow_mut().add_entity(entity);
                id
            };
            let plank = add("plank", (0.0, 0.0));
            let ball = add("ball", (0.0, 100.0));
            (plank, ball, scene.create_entity("plain").unwrap())
        };
        let lua = session.lua.lua();
        let globals = lua.globals();
        globals.set("PLANK", plank.to_string()).unwrap();
        globals.set("BALL", ball.to_string()).unwrap();
        globals.set("PLAIN", plain.to_string()).unwrap();

        let results: String = lua
            .load(
                r#"
                local shown = {}
                local function note(value) shown[#shown + 1] = tostring(value) end
                local hinge = add_joint(PLANK, nil, "hinge", {x = 0, y = 10, min = 0, max = 45})
                local rope = add_joint(BALL, PLANK, "rope", {to_y = -50, collide = true})
                note(math.type(hinge))
                note(hinge ~= rope)
                note(set_joint_motor(hinge, 90))
                note(set_joint_motor(hinge, 90, 1000))
                note(get_joint(BALL))
                note(remove_joint(rope))
                note(remove_joint(rope))
                note(set_joint_motor(rope, 1))
                return table.concat(shown, " ")
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "integer true true true nil true false false");

        let errors: Vec<String> = lua
            .load(
                r#"
                local function message(...) return tostring(select(2, pcall(...))) end
                local rope = add_joint(BALL, nil, "rope")
                return {
                    message(add_joint, PLANK, nil, "glue"),
                    message(add_joint, PLANK, nil, "rope", {lenght = 5}),
                    message(add_joint, PLAIN, nil, "hinge"),
                    message(add_joint, PLANK, PLANK, "weld"),
                    message(add_joint, PLANK, nil, "hinge", {min = 10, max = 0}),
                    message(set_joint_motor, rope, 5),
                }
                "#,
            )
            .eval()
            .unwrap();
        for (error, expected) in errors.iter().zip([
            "unknown joint \"glue\"",
            "unknown option 'lenght'",
            "no physics body",
            "itself",
            "limits",
            "a rope has no motor",
        ]) {
            assert!(error.contains(expected), "{}", error);
        }
    }

    #[test]
    fn test_emit_particles() {
        use rust_2d_game_engine::render::{MAX_BURST, ParticleSettings};

        let session = setup("emit_particles");
        let (emitter, plain) = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let emitter = scene.create_entity("sparks").unwrap();
            let entity = scene.get_entity_mut(emitter).unwrap();
            entity.set_position(10.0, 20.0, 3.0).unwrap();
            for (name, value) in ParticleSettings::default().attributes() {
                entity.set_or_create_attribute(name, value).unwrap();
            }
            (emitter, scene.create_entity("plain").unwrap())
        };
        let lua = session.lua.lua();
        let globals = lua.globals();
        globals.set("SCENE", session.scene_id.to_string()).unwrap();
        globals.set("EMITTER", emitter.to_string()).unwrap();
        globals.set("PLAIN", plain.to_string()).unwrap();

        lua.load(
            r#"
            emit_particles(SCENE, EMITTER, 12)
            emit_particles(SCENE, EMITTER, 5, 40, 50)
            emit_particles(SCENE, EMITTER, 1e9)
            emit_particles(SCENE, EMITTER, -5)
            "#,
        )
        .exec()
        .unwrap();
        let bursts = session.lua.take_particle_bursts();
        let summary: Vec<(u32, (f32, f32), f32)> = bursts
            .iter()
            .map(|burst| (burst.count, burst.origin, burst.z))
            .collect();
        assert_eq!(
            summary,
            vec![
                (12, (10.0, 20.0), 3.0),
                (5, (40.0, 50.0), 3.0),
                (MAX_BURST, (10.0, 20.0), 3.0),
            ],
            "a negative count emits nothing"
        );
        assert!(session.lua.take_particle_bursts().is_empty(), "taken");

        let failures: Vec<bool> = lua
            .load(
                r#"
                return {
                    (pcall(emit_particles, SCENE, PLAIN, 3)),
                    (pcall(emit_particles, SCENE, EMITTER, 3, 1)),
                    (pcall(emit_particles, SCENE, EMITTER, 0/0)),
                    (pcall(emit_particles, SCENE, "not an id", 3)),
                }
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(failures, vec![false; 4]);
    }

    #[test]
    fn test_gamepad_bindings() {
        use rust_2d_game_engine::input::{GamepadAxis, GamepadButton, GamepadEvent};

        let session = setup("gamepad_bindings");
        session.input.borrow_mut().handle_gamepad_events([
            GamepadEvent::Connected { gamepad: 4 },
            GamepadEvent::Connected { gamepad: 9 },
            GamepadEvent::ButtonPressed {
                gamepad: 9,
                button: GamepadButton::South,
            },
            GamepadEvent::AxisMoved {
                gamepad: 4,
                axis: GamepadAxis::LeftStickX,
                value: -1.0,
            },
        ]);
        let lua = session.lua.lua();
        let results: String = lua
            .load(
                r##"
                local function show(...)
                    local shown = {}
                    for i = 1, select("#", ...) do
                        shown[i] = tostring((select(i, ...)))
                    end
                    return table.concat(shown, " ")
                end
                return show(
                    get_gamepad_count(),
                    is_gamepad_pressed("a"), is_gamepad_pressed("A", 1), is_gamepad_pressed("a", 2),
                    is_gamepad_just_pressed("cross"), is_gamepad_just_released("a"),
                    get_gamepad_axis("left_x"), get_gamepad_axis("left_x", 2), get_gamepad_axis("rt"))
                "##,
            )
            .eval()
            .unwrap();
        assert_eq!(results, "2 true false true true false -1.0 0.0 0.0");

        let failures: Vec<bool> = lua
            .load(
                r#"
                return {
                    (pcall(is_gamepad_pressed, "jump")),
                    (pcall(is_gamepad_pressed, "a", 0)),
                    (pcall(get_gamepad_axis, "left")),
                }
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(failures, vec![false; 3]);
    }

    #[test]
    fn test_get_velocity() {
        let session = setup("get_velocity");
        let body = {
            let mut manager = session.scene_manager.borrow_mut();
            let scene = manager.get_scene_mut(session.scene_id).unwrap();
            let props = rust_2d_game_engine::scene::PhysicsProperties {
                is_movable: true,
                ..Default::default()
            };
            let body = scene
                .create_physical_entity("mover", (0.0, 0.0, 0.0), props)
                .unwrap();
            session
                .physics
                .borrow_mut()
                .add_entity(scene.get_entity(body).unwrap());
            body
        };
        let lua = session.lua.lua();
        lua.globals().set("BODY", body.to_string()).unwrap();
        let (vx, vy): (f32, f32) = lua
            .load("set_velocity(BODY, 30, -40) return get_velocity(BODY)")
            .eval()
            .unwrap();
        assert_eq!((vx, vy), (30.0, -40.0));
        let dropped: bool = lua
            .load("return drop_through_platforms(BODY)")
            .eval()
            .unwrap();
        assert!(!dropped, "on no platform");
        let missing: (bool, bool) = lua
            .load(
                r#"
                local nobody = "00000000-0000-0000-0000-000000000000"
                return (pcall(get_velocity, nobody)), (pcall(drop_through_platforms, nobody))
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(missing, (false, false));
    }
}

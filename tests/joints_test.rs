//! Joints: bodies held to each other, or to the world, by hinges, sliders,
//! ropes, springs and welds.

use rust_2d_game_engine::physics::{
    JointKind, JointSpec, PhysicsEngine, joint_target, planned_joint,
};
use rust_2d_game_engine::scene::{AttributeValue, PhysicsProperties, Scene};
use uuid::Uuid;

/// Hilltop Hop's gravity: things fall at game speed.
const GRAVITY: f32 = 1500.0;

/// A body that moves and turns, `size` big, its top-left at `at`.
fn body(scene: &mut Scene, name: &str, at: (f32, f32), size: (f32, f32), gravity: bool) -> Uuid {
    let id = scene
        .create_physical_entity(
            name,
            (at.0, at.1, 0.0),
            PhysicsProperties {
                is_movable: true,
                affected_by_gravity: gravity,
                has_collision: true,
                can_rotate: true,
                ..Default::default()
            },
        )
        .unwrap();
    set(scene, id, "collider_width", AttributeValue::Float(size.0));
    set(scene, id, "collider_height", AttributeValue::Float(size.1));
    id
}

fn set(scene: &mut Scene, id: Uuid, name: &str, value: AttributeValue) {
    scene
        .get_entity_mut(id)
        .unwrap()
        .set_or_create_attribute(name, value)
        .unwrap();
}

fn text(value: &str) -> AttributeValue {
    AttributeValue::String(value.to_string())
}

fn world() -> (Scene, PhysicsEngine) {
    let mut physics = PhysicsEngine::new();
    physics.set_gravity(0.0, GRAVITY);
    (Scene::new("joints").unwrap(), physics)
}

fn steps(physics: &mut PhysicsEngine, scene: &mut Scene, count: usize) {
    for _ in 0..count {
        physics.step(scene);
    }
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn rotation(scene: &Scene, id: Uuid) -> f32 {
    scene
        .get_entity(id)
        .unwrap()
        .get_float("rotation")
        .unwrap_or(0.0)
}

fn top_left(scene: &Scene, id: Uuid) -> (f32, f32) {
    let entity = scene.get_entity(id).unwrap();
    (entity.get_x(), entity.get_y())
}

#[test]
fn test_hinges_turn_around_their_point_within_limits() {
    // A plank hinged to the world at its left end swings down around it
    let (mut scene, mut physics) = world();
    let plank = body(&mut scene, "plank", (100.0, 100.0), (100.0, 20.0), true);
    physics.load_scene(&scene);
    let mut spec = JointSpec::new(JointKind::Hinge);
    spec.anchor = [Some(0.0), Some(10.0)];
    let hinge = physics.add_joint(plank, None, &spec).unwrap();
    steps(&mut physics, &mut scene, 20);
    assert!(
        rotation(&scene, plank) > 45.0,
        "{}",
        rotation(&scene, plank)
    );
    let [on_plank, in_world] = physics.joint_ends(hinge).unwrap();
    assert_eq!(in_world, (100.0, 110.0));
    assert!(distance(on_plank, in_world) < 0.5, "{:?}", on_plank);

    // Limited to 45° from where it starts, it stops there
    let (mut scene, mut physics) = world();
    let plank = body(&mut scene, "plank", (100.0, 100.0), (100.0, 20.0), true);
    physics.load_scene(&scene);
    spec.limits = [Some(0.0), Some(45.0)];
    let hinge = physics.add_joint(plank, None, &spec).unwrap();
    steps(&mut physics, &mut scene, 120);
    assert!((rotation(&scene, plank) - 45.0).abs() < 1.0);

    // Taken away, the plank falls
    assert!(physics.remove_joint(hinge));
    assert!(!physics.remove_joint(hinge), "gone already");
    let before = top_left(&scene, plank).1;
    steps(&mut physics, &mut scene, 20);
    assert!(top_left(&scene, plank).1 > before + 20.0);
}

#[test]
fn test_motors_turn_hinges_and_move_sliders() {
    // A wheel's motor turns it at its speed, clockwise for a positive one
    let (mut scene, mut physics) = world();
    let wheel = body(&mut scene, "wheel", (100.0, 100.0), (32.0, 32.0), false);
    physics.load_scene(&scene);
    let mut spec = JointSpec::new(JointKind::Hinge);
    spec.motor_speed = Some(180.0);
    let axle = physics.add_joint(wheel, None, &spec).unwrap();
    steps(&mut physics, &mut scene, 10);
    let spin = physics.get_angular_velocity(wheel).unwrap();
    assert!((spin - std::f32::consts::PI).abs() < 0.05, "{}", spin);
    assert!(rotation(&scene, wheel) > 0.0);
    assert_eq!(physics.set_joint_motor(axle, -90.0, None), Ok(true));
    steps(&mut physics, &mut scene, 10);
    let spin = physics.get_angular_velocity(wheel).unwrap();
    assert!(
        (spin + std::f32::consts::FRAC_PI_2).abs() < 0.05,
        "{}",
        spin
    );
    // A weak motor gets there slowly: torque over the wheel's inertia
    assert_eq!(physics.set_joint_motor(axle, 180.0, Some(1.0e5)), Ok(true));
    steps(&mut physics, &mut scene, 10);
    assert!(physics.get_angular_velocity(wheel).unwrap() < 0.0);
    assert!(physics.set_joint_motor(axle, f32::NAN, None).is_err());

    // Ropes have no motor; a joint that's gone isn't driven
    let rope = physics
        .add_joint(wheel, None, &JointSpec::new(JointKind::Rope))
        .unwrap();
    assert!(physics.set_joint_motor(rope, 10.0, None).is_err());
    physics.remove_joint(axle);
    assert_eq!(physics.set_joint_motor(axle, 10.0, None), Ok(false));

    // A lift on a slider straight down: it falls to its lower limit without
    // turning or going sideways, and its motor takes it up again
    let (mut scene, mut physics) = world();
    let lift = body(&mut scene, "lift", (100.0, 100.0), (60.0, 10.0), true);
    physics.load_scene(&scene);
    let mut spec = JointSpec::new(JointKind::Slider);
    spec.angle = 90.0;
    spec.limits = [Some(0.0), Some(100.0)];
    let slider = physics.add_joint(lift, None, &spec).unwrap();
    steps(&mut physics, &mut scene, 60);
    let (x, y) = top_left(&scene, lift);
    assert!(
        (y - 200.0).abs() < 1.0 && (x - 100.0).abs() < 0.1,
        "{:?}",
        (x, y)
    );
    assert!(rotation(&scene, lift).abs() < 0.1);
    physics.set_joint_motor(slider, -50.0, None).unwrap();
    steps(&mut physics, &mut scene, 60);
    let y = top_left(&scene, lift).1;
    assert!(
        (150.0..153.0).contains(&y),
        "up 50 in a second, against gravity: {}",
        y
    );
}

#[test]
fn test_ropes_and_springs_hold_their_length() {
    // A ball on a rope from 100 above, pushed sideways: it swings, never
    // farther than 100 from its point
    let (mut scene, mut physics) = world();
    let ball = body(&mut scene, "ball", (100.0, 200.0), (20.0, 20.0), true);
    physics.load_scene(&scene);
    let mut spec = JointSpec::new(JointKind::Rope);
    spec.offset = (0.0, -100.0);
    let rope = physics.add_joint(ball, None, &spec).unwrap();
    assert_eq!(physics.joint_ends(rope).unwrap()[1], (110.0, 110.0));
    physics.set_velocity(ball, (400.0, 0.0));
    let mut longest: f32 = 0.0;
    let mut farthest_right: f32 = 0.0;
    for _ in 0..120 {
        physics.step(&mut scene);
        let [end, hook] = physics.joint_ends(rope).unwrap();
        longest = longest.max(distance(end, hook));
        farthest_right = farthest_right.max(end.0);
    }
    assert!(longest < 100.5, "{}", longest);
    assert!(farthest_right > 140.0, "it swings: {}", farthest_right);

    // A shorter length pulls it up to it
    let (mut scene, mut physics) = world();
    let ball = body(&mut scene, "ball", (100.0, 200.0), (20.0, 20.0), true);
    physics.load_scene(&scene);
    spec.length = Some(50.0);
    let rope = physics.add_joint(ball, None, &spec).unwrap();
    steps(&mut physics, &mut scene, 30);
    let [end, hook] = physics.joint_ends(rope).unwrap();
    assert!(distance(end, hook) < 50.5, "{}", distance(end, hook));

    // A spring hung 100 below its point sags by gravity over its stiffness
    // and bounces around there
    let (mut scene, mut physics) = world();
    let ball = body(&mut scene, "ball", (100.0, 200.0), (20.0, 20.0), true);
    physics.load_scene(&scene);
    let mut spec = JointSpec::new(JointKind::Spring);
    spec.offset = (0.0, -100.0);
    let spring = physics.add_joint(ball, None, &spec).unwrap();
    let mut lengths = Vec::new();
    for _ in 0..240 {
        physics.step(&mut scene);
        let [end, hook] = physics.joint_ends(spring).unwrap();
        lengths.push(distance(end, hook));
    }
    let rest = 100.0 + GRAVITY / rust_2d_game_engine::physics::DEFAULT_SPRING_STIFFNESS;
    let last_second = &lengths[180..];
    let average = last_second.iter().sum::<f32>() / last_second.len() as f32;
    assert!((average - rest).abs() < 5.0, "{} around {}", average, rest);
    let longest = lengths.iter().cloned().fold(0.0, f32::max);
    assert!(longest > rest + 5.0, "it bounces: {}", longest);
}

#[test]
fn test_welds_hold_bodies_together() {
    let (mut scene, mut physics) = world();
    physics.set_gravity(0.0, 0.0);
    let a = body(&mut scene, "a", (100.0, 100.0), (20.0, 20.0), false);
    let b = body(&mut scene, "b", (130.0, 100.0), (20.0, 20.0), false);
    physics.load_scene(&scene);
    physics
        .add_joint(b, Some(a), &JointSpec::new(JointKind::Weld))
        .unwrap();
    // Pushed at one end, the pair moves and turns as one
    physics.set_velocity(a, (0.0, 100.0));
    steps(&mut physics, &mut scene, 60);
    let middle = |id| {
        let (x, y) = top_left(&scene, id);
        (x + 10.0, y + 10.0)
    };
    assert!((distance(middle(a), middle(b)) - 30.0).abs() < 0.5);
    assert!((rotation(&scene, a) - rotation(&scene, b)).abs() < 0.5);
    assert!(middle(a).1 > 120.0, "{:?}", middle(a));
}

#[test]
fn test_joints_come_from_attributes() {
    let (mut scene, mut physics) = world();
    // A seat on a rope from a fixed beam, named by joint_to
    let beam = scene
        .create_physical_entity("beam", (0.0, 0.0, 0.0), PhysicsProperties::default())
        .unwrap();
    set(
        &mut scene,
        beam,
        "collider_width",
        AttributeValue::Float(200.0),
    );
    set(
        &mut scene,
        beam,
        "collider_height",
        AttributeValue::Float(10.0),
    );
    let seat = body(&mut scene, "seat", (90.0, 100.0), (20.0, 10.0), true);
    set(&mut scene, seat, "joint", text("rope"));
    set(&mut scene, seat, "joint_to", text("beam"));
    set(&mut scene, seat, "joint_to_y", AttributeValue::Float(-95.0));
    // A cart whose wheel, under it, is hinged to it: to its own cart, not
    // to another of that name
    let decoy = body(&mut scene, "cart", (600.0, 100.0), (60.0, 20.0), false);
    let cart = body(&mut scene, "cart", (300.0, 100.0), (60.0, 20.0), false);
    // (put under the cart where it is: under its middle)
    let wheel = body(&mut scene, "wheel", (300.0, 120.0), (20.0, 20.0), false);
    scene.set_parent(wheel, Some(cart)).unwrap();
    set(&mut scene, wheel, "joint", text("hinge"));
    set(&mut scene, wheel, "joint_to", text("cart"));
    set(
        &mut scene,
        wheel,
        "joint_motor_speed",
        AttributeValue::Float(90.0),
    );
    // Joints that can't be made: an unknown kind, an unknown name
    let odd = body(&mut scene, "odd", (0.0, 300.0), (10.0, 10.0), false);
    set(&mut scene, odd, "joint", text("teleporter"));
    let lost = body(&mut scene, "lost", (50.0, 300.0), (10.0, 10.0), false);
    set(&mut scene, lost, "joint", text("rope"));
    set(&mut scene, lost, "joint_to", text("nobody"));
    let seat_entity = scene.get_entity(seat).unwrap().clone();
    assert_eq!(joint_target(&scene, &seat_entity, "beam"), Some(beam));
    let wheel_entity = scene.get_entity(wheel).unwrap().clone();
    assert_eq!(joint_target(&scene, &wheel_entity, "cart"), Some(cart));
    assert_eq!(
        joint_target(&scene, &wheel_entity, "wheel"),
        None,
        "never itself"
    );
    assert_ne!(decoy, cart);

    physics.load_scene(&scene);
    let rope = physics.entity_joint(seat).expect("the seat's rope");
    let [end, hook] = physics.joint_ends(rope).unwrap();
    assert_eq!(end, (100.0, 105.0));
    assert!(distance(hook, (100.0, 10.0)) < 0.01, "{:?}", hook);
    let axle = physics.entity_joint(wheel).expect("the wheel's axle");
    assert_eq!(physics.entity_joint(odd), None);
    assert_eq!(physics.entity_joint(lost), None);
    // The world's anchor isn't one of the entities' bodies
    assert_eq!(physics.rigid_body_count(), 7);

    // The motor turns the wheel on its cart's axle
    steps(&mut physics, &mut scene, 10);
    assert!(physics.get_angular_velocity(wheel).unwrap() > 1.5);
    let [on_wheel, on_cart] = physics.joint_ends(axle).unwrap();
    assert!(distance(on_wheel, (310.0, 130.0)) < 0.5, "{:?}", on_wheel);
    assert!(distance(on_wheel, on_cart) < 0.5);

    // A body's joints go with it
    physics.remove_entity(cart);
    assert_eq!(physics.joint_ends(axle), None);
    assert_eq!(physics.entity_joint(wheel), None);
    assert!(physics.entity_joint(seat).is_some());
}

#[test]
fn test_joint_settings_are_checked() {
    assert!(JointSpec::new(JointKind::Hinge).check().is_ok());
    let refused = |change: fn(&mut JointSpec)| {
        let mut spec = JointSpec::new(JointKind::Slider);
        change(&mut spec);
        spec.check().is_err()
    };
    assert!(refused(|spec| spec.length = Some(-1.0)));
    assert!(refused(|spec| spec.limits = [Some(10.0), Some(0.0)]));
    assert!(refused(|spec| spec.offset = (f32::NAN, 0.0)));
    assert!(refused(|spec| spec.motor_force = Some(-1.0)));
    assert!(refused(|spec| spec.stiffness = -1.0));
    assert!(refused(|spec| spec.anchor = [Some(f32::INFINITY), None]));

    let (mut scene, mut physics) = world();
    let a = body(&mut scene, "a", (0.0, 0.0), (10.0, 10.0), false);
    let ghost = scene.create_entity("ghost").unwrap();
    physics.load_scene(&scene);
    let hinge = JointSpec::new(JointKind::Hinge);
    assert!(physics.add_joint(a, Some(a), &hinge).is_err(), "to itself");
    assert!(physics.add_joint(ghost, None, &hinge).is_err(), "no body");
    assert!(physics.add_joint(a, Some(ghost), &hinge).is_err());

    // Attributes: an empty joint is none, an unknown kind a problem
    set(&mut scene, a, "joint", text(""));
    let entity = scene.get_entity(a).unwrap().clone();
    assert_eq!(JointSpec::from_entity(&entity), Ok(None));
    set(&mut scene, a, "joint", text("glue"));
    let entity = scene.get_entity(a).unwrap().clone();
    let problem = JointSpec::from_entity(&entity).unwrap_err();
    assert!(
        problem.contains("hinge, slider, rope, spring or weld"),
        "{}",
        problem
    );
    let b = body(&mut scene, "b", (50.0, 0.0), (10.0, 10.0), false);
    set(&mut scene, b, "joint", AttributeValue::Integer(3));
    let entity = scene.get_entity(b).unwrap().clone();
    assert!(JointSpec::from_entity(&entity).is_err(), "not text");
    assert_eq!(JointKind::from_name("spring"), Some(JointKind::Spring));
    assert!(
        JointKind::ALL
            .iter()
            .all(|kind| JointKind::from_name(kind.name()) == Some(*kind))
    );
}

#[test]
fn test_planned_joints_are_where_the_joints_go() {
    // A 40 x 20 plank turned 90° (clockwise), hinged at its left edge's
    // middle, which is now above its middle
    let (mut scene, mut physics) = world();
    let plank = body(&mut scene, "plank", (100.0, 50.0), (40.0, 20.0), false);
    set(&mut scene, plank, "rotation", AttributeValue::Float(90.0));
    set(&mut scene, plank, "joint", text("hinge"));
    set(&mut scene, plank, "joint_x", AttributeValue::Float(0.0));
    set(&mut scene, plank, "joint_y", AttributeValue::Float(10.0));
    let ball = body(&mut scene, "ball", (300.0, 100.0), (20.0, 20.0), false);
    set(&mut scene, ball, "joint", text("spring"));
    set(&mut scene, ball, "joint_to", text("plank"));
    set(&mut scene, ball, "joint_to_x", AttributeValue::Float(-50.0));

    let entity = scene.get_entity(plank).unwrap().clone();
    let (hinge, joined) = planned_joint(&scene, &entity).unwrap();
    assert_eq!(hinge.kind, JointKind::Hinge);
    assert!(
        distance(hinge.ends[0], (120.0, 40.0)) < 0.01,
        "{:?}",
        hinge.ends
    );
    assert_eq!(
        (hinge.ends[0], joined),
        (hinge.ends[1], None),
        "to the world"
    );
    let entity = scene.get_entity(ball).unwrap().clone();
    let (spring, joined) = planned_joint(&scene, &entity).unwrap();
    assert_eq!(spring.ends, [(310.0, 110.0), (260.0, 110.0)]);
    assert_eq!(joined, Some((120.0, 60.0)), "the plank's middle");

    // The physics puts them there
    physics.load_scene(&scene);
    let ends = physics
        .joint_ends(physics.entity_joint(plank).unwrap())
        .unwrap();
    assert!(distance(ends[0], (120.0, 40.0)) < 0.01, "{:?}", ends);
    let ends = physics
        .joint_ends(physics.entity_joint(ball).unwrap())
        .unwrap();
    assert!(distance(ends[1], (260.0, 110.0)) < 0.01, "{:?}", ends);
    // Outlines list them in the order they were made
    let outlines = physics.joint_outlines();
    assert_eq!(outlines.len(), 2);
    assert_eq!(outlines[1].kind, JointKind::Spring);
}

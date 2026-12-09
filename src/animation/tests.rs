use super::*;
use crate::scene::Scene;

fn key(time: f32, value: KeyValue, ease: Option<&str>) -> Keyframe {
    Keyframe {
        time,
        value,
        ease: ease.map(str::to_string),
    }
}

fn number(value: Option<KeyValue>) -> f32 {
    match value {
        Some(KeyValue::Number(n)) => n,
        other => panic!("a number: {:?}", other),
    }
}

#[test]
fn test_clips_read_and_write_their_files() {
    let text = r##"{
        "length": 2,
        "looping": true,
        "tracks": [{"attribute": "x", "keys": [
            {"time": 1, "value": 10, "ease": "quad_in"},
            {"time": 0, "value": 0}
        ]}, {"target": "arm/hand", "attribute": "tint", "keys": [
            {"time": 0, "value": "#ff0000"}
        ]}, {"attribute": "scale", "keys": [{"time": 0, "value": [1, 2]}]},
        {"attribute": "visible", "keys": [{"time": 0.5, "value": false, "ease": "step"}]}],
        "events": [{"time": 1.5, "name": "land"}, {"time": 0.5, "name": "jump"}]
    }"##;
    let clip = AnimationClip::from_json(text).unwrap();
    assert!(clip.looping);
    let times: Vec<f32> = clip.tracks[0].keys.iter().map(|key| key.time).collect();
    assert_eq!(times, [0.0, 1.0], "keys in time order");
    assert_eq!(clip.events[0].name, "jump");
    assert_eq!(clip.tracks[2].keys[0].value, KeyValue::Vector([1.0, 2.0]));
    assert_eq!(clip.tracks[3].keys[0].value, KeyValue::Boolean(false));
    assert_eq!(AnimationClip::from_json(&clip.to_json()).unwrap(), clip);

    for (text, problem) in [
        (r#"{"length": -1}"#, "length"),
        (
            r#"{"length": 1, "tracks": [{"attribute": "x", "keys": [{"time": 2, "value": 0}]}]}"#,
            "outside the clip",
        ),
        (
            r#"{"length": 1, "tracks": [{"attribute": "x", "keys": [{"time": 0, "value": 0, "ease": "wobbly"}]}]}"#,
            "unknown ease",
        ),
        (
            r#"{"length": 1, "tracks": [{"attribute": " ", "keys": []}]}"#,
            "no attribute",
        ),
        (
            r#"{"length": 1, "events": [{"time": 5, "name": "late"}]}"#,
            "late",
        ),
        ("not json", "expected"),
    ] {
        let error = AnimationClip::from_json(text).unwrap_err();
        assert!(error.contains(problem), "{}: {}", text, error);
    }
}

#[test]
fn test_tracks_go_through_their_keys() {
    let track = Track {
        target: String::new(),
        attribute: "x".into(),
        keys: vec![
            key(1.0, KeyValue::Number(0.0), None),
            key(2.0, KeyValue::Number(10.0), Some("quad_in")),
            key(3.0, KeyValue::Number(20.0), Some(STEP)),
            key(4.0, KeyValue::Number(40.0), None),
        ],
    };
    assert_eq!(number(track.sample(0.0)), 0.0, "the first key before it");
    assert_eq!(number(track.sample(1.5)), 5.0, "linear");
    assert_eq!(
        number(track.sample(2.5)),
        12.5,
        "quad_in: a quarter of the way"
    );
    assert_eq!(number(track.sample(3.9)), 20.0, "step: held");
    assert_eq!(number(track.sample(4.0)), 40.0);
    assert_eq!(number(track.sample(9.0)), 40.0, "the last key after it");
    assert_eq!(
        Track {
            keys: vec![],
            ..track.clone()
        }
        .sample(1.0),
        None
    );

    let blended = |from: KeyValue, to: KeyValue| {
        let track = Track {
            target: String::new(),
            attribute: "a".into(),
            keys: vec![key(0.0, from, None), key(1.0, to, None)],
        };
        track.sample(0.5).unwrap()
    };
    assert_eq!(
        blended(KeyValue::Vector([0.0, 2.0]), KeyValue::Vector([2.0, 4.0])),
        KeyValue::Vector([1.0, 3.0])
    );
    assert_eq!(
        blended(
            KeyValue::Text("#000000".into()),
            KeyValue::Text("#ff000080".into())
        ),
        KeyValue::Text("#800000c0".into()),
        "colors blend, alpha too"
    );
    assert_eq!(
        blended(KeyValue::Text("idle".into()), KeyValue::Text("run".into())),
        KeyValue::Text("idle".into()),
        "other text holds"
    );
}

/// A body with an arm, which has a hand.
fn puppet() -> (Scene, Uuid, Uuid, Uuid) {
    let mut scene = Scene::new("puppet").unwrap();
    let body = scene.create_entity("body").unwrap();
    let arm = scene.create_entity("arm").unwrap();
    let hand = scene.create_entity("hand").unwrap();
    scene.get_entity_mut(arm).unwrap().parent = Some(body);
    scene.get_entity_mut(hand).unwrap().parent = Some(arm);
    let entity = scene.get_entity_mut(body).unwrap();
    entity
        .set_or_create_attribute("frame", AttributeValue::Integer(0))
        .unwrap();
    (scene, body, arm, hand)
}

fn track(target: &str, attribute: &str, keys: Vec<Keyframe>) -> Track {
    Track {
        target: target.into(),
        attribute: attribute.into(),
        keys,
    }
}

#[test]
fn test_clips_pose_entities_and_their_children() {
    let (mut scene, body, arm, hand) = puppet();
    let clip = AnimationClip {
        length: 1.0,
        looping: false,
        tracks: vec![
            track(
                "",
                "x",
                vec![
                    key(0.0, KeyValue::Number(0.0), None),
                    key(1.0, KeyValue::Number(100.0), None),
                ],
            ),
            track(
                "",
                "frame",
                vec![
                    key(0.0, KeyValue::Number(0.0), None),
                    key(1.0, KeyValue::Number(3.0), None),
                ],
            ),
            track(
                "arm",
                "rotation",
                vec![key(0.0, KeyValue::Number(45.0), None)],
            ),
            track(
                "arm/hand",
                "opacity",
                vec![key(0.0, KeyValue::Number(0.5), None)],
            ),
            track(
                "leg",
                "rotation",
                vec![key(0.0, KeyValue::Number(1.0), None)],
            ),
            track(
                "",
                "frame_size",
                vec![key(0.0, KeyValue::Boolean(true), None)],
            ),
        ],
        events: Vec::new(),
    };
    scene
        .get_entity_mut(body)
        .unwrap()
        .set_or_create_attribute("frame_size", AttributeValue::Vector2(8.0, 8.0))
        .unwrap();
    let posed = pose(&mut scene, body, &clip, 0.5);
    let entity = |id: Uuid| scene.get_entity(id).unwrap();
    assert_eq!(entity(body).get_float("x"), Some(50.0));
    assert_eq!(
        entity(body).attribute("frame").map(|a| a.value.clone()),
        Some(AttributeValue::Integer(2)),
        "an Integer attribute rounds"
    );
    assert_eq!(entity(arm).get_float("rotation"), Some(45.0), "made");
    assert_eq!(entity(hand).get_float("opacity"), Some(0.5));
    assert_eq!(posed.moved, vec![body]);
    assert_eq!(posed.problems.len(), 2, "{:?}", posed.problems);
    assert!(posed.problems[0].contains("leg"));
    assert!(posed.problems[1].contains("frame_size"));

    // Posed the same again, nothing moves
    assert!(pose(&mut scene, body, &clip, 0.5).moved.is_empty());
}

#[test]
fn test_entities_play_their_clips() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, clip: &AnimationClip| clip.save(&dir.path().join(name)).unwrap();
    let mut wave = AnimationClip::new(1.0);
    wave.looping = true;
    wave.tracks.push(track(
        "arm",
        "rotation",
        vec![
            key(0.0, KeyValue::Number(0.0), None),
            key(1.0, KeyValue::Number(90.0), None),
        ],
    ));
    wave.events = vec![
        ClipEvent {
            time: 0.0,
            name: "start".into(),
        },
        ClipEvent {
            time: 0.5,
            name: "half".into(),
        },
    ];
    write("wave.anim", &wave);
    let mut once = wave.clone();
    once.looping = false;
    write("once.anim", &once);

    let (mut scene, body, arm, _) = puppet();
    let set = |scene: &mut Scene, name: &str, value: AttributeValue| {
        scene
            .get_entity_mut(body)
            .unwrap()
            .set_or_create_attribute(name, value)
            .unwrap();
    };
    set(
        &mut scene,
        CLIP_ATTRIBUTE,
        AttributeValue::String("wave.anim".into()),
    );
    let mut library = ClipLibrary::default();
    let mut advance = |scene: &mut Scene, dt: f32| {
        advance_clips(scene, dt, &mut library, |path| dir.path().join(path))
    };
    let names = |frame: &ClipFrame| -> Vec<String> {
        frame
            .events
            .iter()
            .map(|event| event.name.clone())
            .collect()
    };
    let rotation = |scene: &Scene| scene.get_entity(arm).unwrap().get_float("rotation");

    let frame = advance(&mut scene, 0.25);
    assert_eq!(names(&frame), ["start"]);
    assert_eq!(frame.events[0].clip, "wave.anim");
    assert_eq!(rotation(&scene), Some(22.5));
    assert_eq!(names(&advance(&mut scene, 0.5)), ["half"]);
    // Around the end: it loops, and starts again
    assert_eq!(names(&advance(&mut scene, 0.5)), ["start"]);
    assert_eq!(rotation(&scene), Some(22.5));
    // Half speed, then held
    set(&mut scene, CLIP_SPEED, AttributeValue::Float(0.5));
    advance(&mut scene, 0.5);
    assert_eq!(rotation(&scene), Some(45.0));
    set(&mut scene, CLIP_SPEED, AttributeValue::Float(0.0));
    assert!(advance(&mut scene, 1.0).events.is_empty());
    assert_eq!(rotation(&scene), Some(45.0));

    // Once: it stops at its end, saying so once
    set(&mut scene, CLIP_SPEED, AttributeValue::Float(1.0));
    set(
        &mut scene,
        CLIP_ATTRIBUTE,
        AttributeValue::String("once.anim".into()),
    );
    set(&mut scene, CLIP_TIME, AttributeValue::Float(0.9));
    assert_eq!(names(&advance(&mut scene, 0.5)), ["finished"]);
    assert_eq!(rotation(&scene), Some(90.0));
    assert!(advance(&mut scene, 0.5).events.is_empty());
    // ...unless the entity says to loop
    set(&mut scene, CLIP_LOOP, AttributeValue::Boolean(true));
    assert_eq!(names(&advance(&mut scene, 0.1)), ["start"]);

    // A clip that can't be read is a problem; inactive entities don't play
    set(
        &mut scene,
        CLIP_ATTRIBUTE,
        AttributeValue::String("missing.anim".into()),
    );
    let frame = advance(&mut scene, 0.1);
    assert!(
        frame.problems[0].contains("missing.anim"),
        "{:?}",
        frame.problems
    );
    set(
        &mut scene,
        CLIP_ATTRIBUTE,
        AttributeValue::String("wave.anim".into()),
    );
    scene.get_entity_mut(body).unwrap().active = false;
    let before = scene.get_entity(body).unwrap().get_float(CLIP_TIME);
    advance(&mut scene, 0.3);
    assert_eq!(scene.get_entity(body).unwrap().get_float(CLIP_TIME), before);
}

#[test]
fn test_the_library_reads_a_changed_clip_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("idle.anim");
    AnimationClip::new(1.0).save(&path).unwrap();
    let mut library = ClipLibrary::default();
    assert_eq!(library.get(&path).unwrap().length, 1.0);
    AnimationClip::new(2.0).save(&path).unwrap();
    // Changed on disk; checked again once the interval has passed
    for loaded in library.clips.values_mut() {
        loaded.checked -= CHECK_INTERVAL;
        loaded.modified = None;
    }
    assert_eq!(library.get(&path).unwrap().length, 2.0);
}

#[test]
fn test_animators_read_and_check_their_files() {
    let text = r#"{
        "start": "idle",
        "states": [
            {"name": "idle", "clip": "idle.anim", "position": [10, 20]},
            {"name": "run", "clip": "run.anim", "speed": 1.5, "loop": true}
        ],
        "transitions": [
            {"from": "idle", "to": "run", "when": ["speed > 10", "grounded"], "blend": 0.2},
            {"from": "*", "to": "idle", "when": ["!grounded"], "at_end": true, "consume": true}
        ]
    }"#;
    let animator = Animator::from_json(text).unwrap();
    assert_eq!(animator.state("run").unwrap().speed, 1.5);
    assert_eq!(animator.state("run").unwrap().looping, Some(true));
    assert_eq!(animator.state("idle").unwrap().speed, 1.0);
    assert_eq!(animator.state("idle").unwrap().position, Some([10.0, 20.0]));
    assert!(animator.transitions[1].at_end && animator.transitions[1].consume);
    assert_eq!(Animator::from_json(&animator.to_json()).unwrap(), animator);

    for (text, problem) in [
        (
            r#"{"start": "walk", "states": [{"name": "idle"}]}"#,
            "no state \"walk\" to start in",
        ),
        (
            r#"{"start": "idle", "states": [{"name": "idle"}, {"name": "idle"}]}"#,
            "two states",
        ),
        (
            r#"{"start": "*", "states": [{"name": "*"}]}"#,
            "can't be named",
        ),
        (
            r#"{"start": "idle", "states": [{"name": "idle", "speed": -1}]}"#,
            "speed",
        ),
        (
            r#"{"start": "idle", "states": [{"name": "idle"}], "transitions": [{"from": "idle", "to": "fly"}]}"#,
            "no state \"fly\"",
        ),
        (
            r#"{"start": "idle", "states": [{"name": "idle"}], "transitions": [{"from": "idle", "to": "idle", "blend": -1}]}"#,
            "blend",
        ),
        (
            r#"{"start": "idle", "states": [{"name": "idle"}], "transitions": [{"from": "idle", "to": "idle", "when": ["speed >"]}]}"#,
            "no value",
        ),
    ] {
        let error = Animator::from_json(text).unwrap_err();
        assert!(error.contains(problem), "{}: {}", text, error);
    }
}

#[test]
fn test_conditions_test_attributes() {
    let mut scene = Scene::new("conditions").unwrap();
    let id = scene.create_entity("hero").unwrap();
    let entity = scene.get_entity_mut(id).unwrap();
    for (name, value) in [
        ("grounded", AttributeValue::Boolean(true)),
        ("speed", AttributeValue::Float(12.5)),
        ("lives", AttributeValue::Integer(0)),
        ("mode", AttributeValue::String("run".into())),
    ] {
        entity.set_or_create_attribute(name, value).unwrap();
    }
    let entity = scene.get_entity(id).unwrap();
    let holds = |text: &str| Condition::parse(text).unwrap().holds(entity);
    for (text, expected) in [
        ("grounded", true),
        ("!grounded", false),
        ("! lives", true),
        ("lives", false),
        ("speed > 10", true),
        ("speed>=12.5", true),
        ("speed < 12.5", false),
        ("speed <= -1", false),
        ("lives == 0", true),
        ("lives != 0", false),
        ("mode == run", true),
        ("mode == \"walk\"", false),
        ("mode != walk", true),
        ("grounded == false", false),
        ("grounded != false", true),
    ] {
        assert_eq!(holds(text), Ok(expected), "{}", text);
    }
    assert!(holds("flying").unwrap_err().contains("no attribute flying"));
    assert!(holds("mode > 3").unwrap_err().contains("isn't a number"));
    assert!(holds("speed == true").is_err());
    for (text, problem) in [
        ("speed >", "no value"),
        ("mode < run", "only with == and !="),
        ("2fast", "isn't an attribute's name"),
        ("", "isn't an attribute's name"),
        ("speed > 1 2", "no value"),
    ] {
        let error = Condition::parse(text).unwrap_err();
        assert!(error.contains(problem), "{:?}: {}", text, error);
    }
}

/// A clip that holds `attribute` at `value`.
fn holding(length: f32, looping: bool, attribute: &str, value: f32) -> AnimationClip {
    let mut clip = AnimationClip::new(length);
    clip.looping = looping;
    clip.tracks.push(track(
        "",
        attribute,
        vec![key(0.0, KeyValue::Number(value), None)],
    ));
    clip
}

/// A hero whose animator, `hero.animator` in `dir`, plays idle (pose 1),
/// run (pose 2, from idle when its speed passes 10) and jump (pose 3, half
/// a second, from any state on its jump trigger, back to idle at its end).
fn animated_hero(dir: &Path) -> (Scene, Uuid) {
    holding(1.0, true, "pose", 1.0)
        .save(&dir.join("idle.anim"))
        .unwrap();
    holding(1.0, true, "pose", 2.0)
        .save(&dir.join("run.anim"))
        .unwrap();
    holding(0.5, false, "pose", 3.0)
        .save(&dir.join("jump.anim"))
        .unwrap();
    std::fs::write(
        dir.join("hero.animator"),
        r#"{
            "start": "idle",
            "states": [
                {"name": "idle", "clip": "idle.anim"},
                {"name": "run", "clip": "run.anim"},
                {"name": "jump", "clip": "jump.anim"}
            ],
            "transitions": [
                {"from": "idle", "to": "run", "when": ["speed > 10"]},
                {"from": "run", "to": "idle", "when": ["speed <= 10"]},
                {"from": "*", "to": "jump", "when": ["jump"], "consume": true},
                {"from": "jump", "to": "idle", "at_end": true}
            ]
        }"#,
    )
    .unwrap();
    let mut scene = Scene::new("animated").unwrap();
    let hero = scene.create_entity("hero").unwrap();
    let entity = scene.get_entity_mut(hero).unwrap();
    for (name, value) in [
        (
            ANIMATOR_ATTRIBUTE,
            AttributeValue::String("hero.animator".into()),
        ),
        ("speed", AttributeValue::Float(0.0)),
        ("jump", AttributeValue::Boolean(false)),
    ] {
        entity.set_or_create_attribute(name, value).unwrap();
    }
    (scene, hero)
}

#[test]
fn test_animators_go_from_state_to_state() {
    let dir = tempfile::tempdir().unwrap();
    let (mut scene, hero) = animated_hero(dir.path());
    let mut clips = ClipLibrary::default();
    let mut animators = Animators::default();
    let mut advance = |scene: &mut Scene, dt: f32| {
        animators.advance(scene, dt, &mut clips, |path| dir.path().join(path))
    };
    let set = |scene: &mut Scene, name: &str, value: AttributeValue| {
        scene
            .get_entity_mut(hero)
            .unwrap()
            .set_or_create_attribute(name, value)
            .unwrap();
    };
    let state = |scene: &Scene| {
        let entity = scene.get_entity(hero).unwrap();
        (
            entity
                .get_string(ANIMATOR_STATE)
                .unwrap_or_default()
                .to_string(),
            entity.get_float("pose"),
        )
    };

    // It starts in idle, playing its clip
    let frame = advance(&mut scene, 0.1);
    assert!(frame.problems.is_empty(), "{:?}", frame.problems);
    assert_eq!(state(&scene), ("idle".into(), Some(1.0)));
    assert_eq!(
        scene.get_entity(hero).unwrap().get_string(CLIP_ATTRIBUTE),
        Some("idle.anim")
    );
    // Fast enough, it runs; slower, it's idle again
    set(&mut scene, "speed", AttributeValue::Float(20.0));
    advance(&mut scene, 0.1);
    assert_eq!(state(&scene), ("run".into(), Some(2.0)));
    set(&mut scene, "speed", AttributeValue::Float(5.0));
    advance(&mut scene, 0.1);
    assert_eq!(state(&scene).0, "idle");

    // The trigger, from any state: taken once, it's reset
    set(&mut scene, "jump", AttributeValue::Boolean(true));
    advance(&mut scene, 0.1);
    assert_eq!(state(&scene), ("jump".into(), Some(3.0)));
    assert_eq!(
        scene.get_entity(hero).unwrap().get_bool("jump"),
        Some(false)
    );
    // ...and back to idle once its clip has ended (half a second)
    advance(&mut scene, 0.3);
    assert_eq!(state(&scene).0, "jump");
    advance(&mut scene, 0.3);
    assert_eq!(state(&scene).0, "jump", "ended this frame");
    advance(&mut scene, 0.1);
    assert_eq!(state(&scene), ("idle".into(), Some(1.0)));

    // A script sends it to a state by naming it (there, transitions go on
    // as usual: fast, it keeps running)
    set(&mut scene, "speed", AttributeValue::Float(20.0));
    set(
        &mut scene,
        ANIMATOR_STATE,
        AttributeValue::String("jump".into()),
    );
    advance(&mut scene, 0.1);
    assert_eq!(state(&scene), ("jump".into(), Some(3.0)));
    advance(&mut scene, 0.5);
    advance(&mut scene, 0.1);
    advance(&mut scene, 0.1);
    assert_eq!(state(&scene), ("run".into(), Some(2.0)));
    // A state that isn't there is a problem; it stays where it was
    set(
        &mut scene,
        ANIMATOR_STATE,
        AttributeValue::String("fly".into()),
    );
    let frame = advance(&mut scene, 0.1);
    assert!(
        frame.problems[0].contains("no state \"fly\""),
        "{:?}",
        frame.problems
    );
    assert_eq!(state(&scene).0, "run");
}

#[test]
fn test_conditions_that_cant_be_tested_are_problems() {
    let dir = tempfile::tempdir().unwrap();
    let (mut scene, hero) = animated_hero(dir.path());
    let entity = scene.get_entity_mut(hero).unwrap();
    let speed = entity.attribute("speed").unwrap().id;
    entity.delete_attribute(speed).unwrap();
    let mut clips = ClipLibrary::default();
    let mut animators = Animators::default();
    animators.advance(&mut scene, 0.1, &mut clips, |path| dir.path().join(path));
    let frame = animators.advance(&mut scene, 0.1, &mut clips, |path| dir.path().join(path));
    assert!(
        frame
            .problems
            .iter()
            .any(|problem| problem.contains("no attribute speed")),
        "{:?}",
        frame.problems
    );
    assert_eq!(animators.state(hero), Some("idle"));
    // An animator that can't be read is a problem too
    scene
        .get_entity_mut(hero)
        .unwrap()
        .set_or_create_attribute(
            ANIMATOR_ATTRIBUTE,
            AttributeValue::String("missing.animator".into()),
        )
        .unwrap();
    let frame = animators.advance(&mut scene, 0.1, &mut clips, |path| dir.path().join(path));
    assert!(
        frame.problems[0].contains("missing.animator"),
        "{:?}",
        frame.problems
    );
    assert_eq!(animators.state(hero), None);
}

#[test]
fn test_states_blend_in_and_at_end_waits_for_a_loop() {
    let dir = tempfile::tempdir().unwrap();
    holding(1.0, true, "x", 0.0)
        .save(&dir.path().join("left.anim"))
        .unwrap();
    let mut right = holding(1.0, true, "x", 100.0);
    // Sprite frames change at once
    right.tracks.push(track(
        "",
        "frame",
        vec![key(0.0, KeyValue::Number(4.0), Some(STEP))],
    ));
    right.save(&dir.path().join("right.anim")).unwrap();
    std::fs::write(
        dir.path().join("swing.animator"),
        r#"{
            "start": "left",
            "states": [
                {"name": "left", "clip": "left.anim"},
                {"name": "right", "clip": "right.anim"}
            ],
            "transitions": [{"from": "left", "to": "right", "at_end": true, "blend": 1}]
        }"#,
    )
    .unwrap();
    let (mut scene, body, _, _) = puppet();
    scene
        .get_entity_mut(body)
        .unwrap()
        .set_or_create_attribute(
            ANIMATOR_ATTRIBUTE,
            AttributeValue::String("swing.animator".into()),
        )
        .unwrap();
    let mut clips = ClipLibrary::default();
    let mut animators = Animators::default();
    let mut advance = |scene: &mut Scene, dt: f32| {
        animators.advance(scene, dt, &mut clips, |path| dir.path().join(path))
    };
    let x = |scene: &Scene| scene.get_entity(body).unwrap().get_x();
    let frame_of = |scene: &Scene| scene.get_entity(body).unwrap().get_float("frame");

    // A clip that loops ends when it goes around: not before
    advance(&mut scene, 0.5);
    advance(&mut scene, 0.4);
    advance(&mut scene, 0.0);
    assert_eq!(
        scene.get_entity(body).unwrap().get_string(ANIMATOR_STATE),
        Some("left")
    );
    let frame = advance(&mut scene, 0.2);
    assert!(frame.moved.is_empty() || x(&scene) == 0.0);
    // Around: the next frame goes right, blending over a second
    advance(&mut scene, 0.0);
    assert_eq!(
        scene.get_entity(body).unwrap().get_string(ANIMATOR_STATE),
        Some("right")
    );
    assert_eq!(frame_of(&scene), Some(4.0), "frames change at once");
    let frame = advance(&mut scene, 0.5);
    assert!((x(&scene) - 50.0).abs() < 0.01, "halfway: {}", x(&scene));
    assert!(frame.moved.contains(&body), "its body follows");
    advance(&mut scene, 0.25);
    assert!((x(&scene) - 75.0).abs() < 0.01, "{}", x(&scene));
    advance(&mut scene, 0.5);
    assert_eq!(x(&scene), 100.0);
}

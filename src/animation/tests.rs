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

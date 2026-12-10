//! Sounds placed in the world: louder near the listener (the middle of the
//! camera's frame), panned to their side, following entities.

mod common;

use common::{TONE_PEAK, TONE_RATE, write_tone};
use rust_2d_game_engine::audio::{AudioEngine, Listener, OfflineOutput, PlayOptions};
use rust_2d_game_engine::input::InputHandler;
use rust_2d_game_engine::physics::PhysicsEngine;
use rust_2d_game_engine::render::RenderEngine;
use rust_2d_game_engine::runtime::GameRuntime;
use rust_2d_game_engine::scene::{AttributeValue, SceneManager};
use std::num::NonZero;
use uuid::Uuid;

/// An engine without a device, mixing into a stereo stream.
fn stereo() -> (AudioEngine, OfflineOutput) {
    AudioEngine::offline(NonZero::new(TONE_RATE).unwrap(), NonZero::new(2).unwrap())
}

const LISTENER: Listener = Listener {
    position: (500.0, 300.0),
    width: 1000.0,
};

/// The loudest sample on the left and on the right over `seconds`.
fn channel_peaks(output: &mut OfflineOutput, seconds: f32) -> [f32; 2] {
    let frames = (seconds * TONE_RATE as f32) as usize;
    let mut peaks = [0.0_f32; 2];
    for (index, sample) in output.by_ref().take(frames * 2).enumerate() {
        peaks[index % 2] = peaks[index % 2].max(sample.abs());
    }
    peaks
}

/// Stop every sound, and play on until they're silent: a stopped sound
/// plays a few milliseconds more, until the audio thread sees it stopped.
fn stop_all(engine: &mut AudioEngine, output: &mut OfflineOutput) {
    engine.stop_all();
    channel_peaks(output, 0.05);
}

fn at(position: (f32, f32)) -> PlayOptions {
    PlayOptions {
        position: Some(position),
        ..PlayOptions::default()
    }
}

/// Whether `peaks` are `expected` times the tone's peak, give or take.
fn near(peaks: [f32; 2], expected: [f32; 2]) -> bool {
    peaks
        .iter()
        .zip(expected)
        .all(|(peak, expected)| (peak - expected * TONE_PEAK).abs() < 0.02)
}

#[test]
fn test_placed_sounds_pan_to_their_side_and_fade_with_distance() {
    let tone = write_tone(0.3);
    let (mut engine, mut output) = stereo();
    engine.set_listener(Some(LISTENER));

    // At the frame's right edge: three quarters as loud, the left ear
    // half of that
    engine.play_sound_with(&tone, at((1000.0, 300.0))).unwrap();
    let peaks = channel_peaks(&mut output, 0.25);
    assert!(near(peaks, [0.375, 0.75]), "{:?}", peaks);
    stop_all(&mut engine, &mut output);

    // In the middle, as recorded; not placed, too
    for options in [at((500.0, 300.0)), PlayOptions::default()] {
        engine.play_sound_with(&tone, options).unwrap();
        let peaks = channel_peaks(&mut output, 0.25);
        assert!(near(peaks, [1.0, 1.0]), "{:?}", peaks);
        stop_all(&mut engine, &mut output);
    }

    // Two frame widths away: silent; carrying farther, heard
    let far = engine.play_sound_with(&tone, at((-1600.0, 300.0))).unwrap();
    assert_eq!(engine.sound_gains(far), Some([0.0, 0.0]));
    assert!(channel_peaks(&mut output, 0.25) == [0.0, 0.0]);
    stop_all(&mut engine, &mut output);
    let carrying = PlayOptions {
        max_distance: Some(4200.0),
        ..at((-1600.0, 300.0))
    };
    engine.play_sound_with(&tone, carrying).unwrap();
    let peaks = channel_peaks(&mut output, 0.25);
    assert!(near(peaks, [0.5, 0.0]), "{:?}", peaks);
    stop_all(&mut engine, &mut output);

    // Without a listener (no camera), as recorded
    engine.set_listener(None);
    let id = engine.play_sound_with(&tone, at((1e5, 0.0))).unwrap();
    assert_eq!(engine.sound_gains(id), Some([1.0, 1.0]));

    // Invalid places and distances are errors
    let bad = engine.play_sound_with(&tone, at((f32::NAN, 0.0)));
    assert!(bad.unwrap_err().contains("position"));
    let bad = PlayOptions {
        max_distance: Some(0.0),
        ..at((0.0, 0.0))
    };
    assert!(
        engine
            .play_sound_with(&tone, bad)
            .unwrap_err()
            .contains("max_distance")
    );
}

#[test]
fn test_a_mono_output_hears_placed_sounds_unpanned() {
    let tone = write_tone(0.3);
    let (mut engine, mut output) = common::offline_audio();
    engine.set_listener(Some(LISTENER));
    let id = engine.play_sound_with(&tone, at((1000.0, 300.0))).unwrap();
    assert_eq!(engine.sound_gains(id), Some([0.75, 0.75]));
    let peak = output
        .by_ref()
        .take((0.25 * TONE_RATE as f32) as usize)
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    assert!((peak - 0.75 * TONE_PEAK).abs() < 0.02, "{}", peak);
}

#[test]
fn test_moving_sounds_glide_from_ear_to_ear() {
    let tone = write_tone(0.5);
    let (mut engine, mut output) = stereo();
    engine.set_listener(Some(LISTENER));
    let looping = PlayOptions {
        looping: true,
        ..at((500.0, 300.0))
    };
    let id = engine.play_sound_with(&tone, looping).unwrap();
    channel_peaks(&mut output, 0.1);

    // To the left edge: the right ear's gain glides down, without a jump
    engine.set_sound_position(id, (0.0, 300.0)).unwrap();
    assert_eq!(engine.sound_position(id), Some((0.0, 300.0)));
    assert_eq!(engine.sound_gains(id), Some([0.75, 0.375]));
    let first = channel_peaks(&mut output, 0.01);
    assert!(first[1] > 0.6 * TONE_PEAK, "gliding: {:?}", first);
    channel_peaks(&mut output, 0.05);
    let after = channel_peaks(&mut output, 0.1);
    assert!(near(after, [0.75, 0.375]), "{:?}", after);

    // The listener moves (the camera follows the player): so do the gains
    engine.set_listener(Some(Listener {
        position: (0.0, 300.0),
        ..LISTENER
    }));
    assert_eq!(engine.sound_gains(id), Some([1.0, 1.0]));

    // A sound that wasn't placed can't be moved
    let plain = engine
        .play_sound_with(&tone, PlayOptions::default())
        .unwrap();
    let error = engine.set_sound_position(plain, (0.0, 0.0)).unwrap_err();
    assert!(error.contains("wasn't played at a position"), "{}", error);
    assert_eq!(engine.sound_gains(plain), None);
}

#[test]
fn test_followers_move_and_stop_when_what_they_follow_is_gone() {
    let tone = write_tone(0.5);
    let (mut engine, mut output) = stereo();
    engine.set_listener(Some(LISTENER));
    let (bee, bomb) = (Uuid::new_v4(), Uuid::new_v4());
    let buzz = engine
        .play_sound_with(
            &tone,
            PlayOptions {
                looping: true,
                follow: Some(bee),
                ..at((500.0, 300.0))
            },
        )
        .unwrap();
    let tick = engine
        .play_sound_with(
            &tone,
            PlayOptions {
                follow: Some(bomb),
                ..at((500.0, 300.0))
            },
        )
        .unwrap();
    engine.move_followers(|target| (target == bee).then_some((1000.0, 300.0)));
    assert_eq!(engine.sound_gains(buzz), Some([0.375, 0.75]));
    // The bomb is gone: its tick plays on where it last was
    assert_eq!(engine.sound_position(tick), Some((500.0, 300.0)));
    assert!(engine.is_playing(tick));

    // A moved follower follows no more
    engine.set_sound_position(tick, (0.0, 300.0)).unwrap();
    engine.move_followers(|_| Some((9999.0, 0.0)));
    assert_eq!(engine.sound_position(tick), Some((0.0, 300.0)));
    assert_eq!(engine.sound_position(buzz), Some((9999.0, 0.0)));

    // The bee is gone: its buzz, a loop, fades out and stops
    engine.move_followers(|_| None);
    channel_peaks(&mut output, 0.2);
    engine.update();
    assert!(engine.is_stopped(buzz));
    assert!(engine.is_playing(tick));
}

#[test]
fn test_scripts_play_sounds_in_the_world() {
    let tone = write_tone(1.0);
    let dir = common::temp_folder("rust2d_positional_");
    let image = dir.path().join("bee.png");
    image::RgbaImage::new(20, 20).save(&image).unwrap();
    let script = dir.path().join("sounds.lua");
    std::fs::write(
        &script,
        format!(
            r#"
local TONE = {tone:?}
function init(scene_id, entity_id)
    local bee = find_entity(scene_id, "bee")
    script_state.state.buzz = play_sound(TONE, {{ follow = bee, loop = true }})
    script_state.state.boom = play_sound(TONE, {{ x = 0, y = 270, max_distance = 960 }})
    script_state.state.plain = play_sound(TONE)
end
"#,
            tone = tone.to_str().unwrap()
        ),
    )
    .unwrap();

    let mut manager = SceneManager::new();
    let scene_id = manager.create_scene("garden").unwrap();
    let scene = manager.get_scene_mut(scene_id).unwrap();
    let camera = scene.default_camera.unwrap();
    let camera = scene.get_entity_mut(camera).unwrap();
    camera.set_camera_size(960.0, 540.0).unwrap();
    camera.set_position(480.0, 270.0, 0.0).unwrap();
    let bee = scene.create_entity("bee").unwrap();
    let entity = scene.get_entity_mut(bee).unwrap();
    entity.add_image(image.clone()).unwrap();
    entity.set_position(900.0, 260.0, 0.0).unwrap();
    let director = scene.create_entity("director").unwrap();
    scene
        .get_entity_mut(director)
        .unwrap()
        .add_script(script)
        .unwrap();
    manager.set_active_scene(scene_id).unwrap();
    let mut runtime = GameRuntime::new(
        manager,
        PhysicsEngine::new(),
        RenderEngine::new(),
        InputHandler::new(),
        stereo().0,
        60,
    );
    runtime.run().unwrap();
    runtime.tick(1.0 / 60.0);
    let id = |name: &str| -> Uuid {
        let id: String = runtime
            .scripting()
            .lua()
            .load(format!("return script_state.state.{}", name))
            .eval()
            .unwrap();
        id.parse().unwrap()
    };
    let (buzz, boom, plain) = (id("buzz"), id("boom"), id("plain"));
    let gains = |runtime: &GameRuntime, sound| runtime.audio().sound_gains(sound).unwrap();

    // The bee's middle is 430 to the right of the frame's
    let [left, right] = gains(&runtime, buzz);
    let loudness = 1.0 - 430.0 / 1920.0;
    assert!((right - loudness).abs() < 1e-4, "{}", right);
    assert!(
        (left - loudness * (1.0 - 430.0 / 960.0)).abs() < 1e-4,
        "{}",
        left
    );
    // The boom, 480 to the left, carries 960
    assert_eq!(gains(&runtime, boom), [0.5, 0.25]);
    assert_eq!(runtime.audio().sound_gains(plain), None, "not placed");

    // The bee flies to the middle: its buzz goes along
    runtime
        .set_entity_attribute(bee, "x", AttributeValue::Float(470.0))
        .unwrap();
    runtime.tick(1.0 / 60.0);
    assert_eq!(gains(&runtime, buzz), [1.0, 1.0]);

    // A script moves the boom
    let lua = |runtime: &GameRuntime, code: &str| runtime.scripting().lua().load(code).exec();
    lua(
        &runtime,
        "set_sound_position(script_state.state.boom, 480, 270)",
    )
    .unwrap();
    assert_eq!(gains(&runtime, boom), [1.0, 1.0]);
    // The bee is gone: its buzz stops
    lua(
        &runtime,
        &format!(r#"remove_entity("{}", "{}")"#, scene_id, bee),
    )
    .unwrap();
    runtime.tick(1.0 / 60.0);
    assert!(runtime.audio().sound_position(buzz).is_some(), "fading out");
    assert!(runtime.audio().sound_gains(boom).is_some());

    // Options that don't go together, and sounds that weren't placed
    for (code, message) in [
        (r#"play_sound("x.wav", { x = 1 })"#, "x and y go together"),
        (
            r#"play_sound("x.wav", { x = 1, y = 2, follow = "8f7c2d6e-0000-4000-8000-000000000000" })"#,
            "not both",
        ),
        (
            r#"play_sound("x.wav", { follow = "8f7c2d6e-0000-4000-8000-000000000000" })"#,
            "isn't in the playing scene",
        ),
        (
            r#"play_sound("x.wav", { max_distance = -1 })"#,
            "max_distance",
        ),
        (
            "set_sound_position(script_state.state.plain, 1, 2)",
            "wasn't played at a position",
        ),
    ] {
        let error = lua(&runtime, code).unwrap_err().to_string();
        assert!(error.contains(message), "{}: {}", code, error);
    }
    lua(&runtime, "set_sound_position(nil, 1, 2)").unwrap();
    runtime.reset();
}

//! How long the game's frames took, part by part (see
//! [`GameRuntime::profile`](super::GameRuntime::profile)).

use std::collections::VecDeque;
use std::time::Duration;

use crate::scripting::ScriptTime;

/// Frames a [`Profile`] keeps.
pub const PROFILE_FRAMES: usize = 240;

/// How long a frame's parts took.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameTimes {
    /// The whole tick (`GameRuntime::tick`): the parts below, input and
    /// audio.
    pub tick: Duration,
    /// Scripts' `update`, timers and tweens, the camera, and input actions.
    pub scripts: Duration,
    /// Scripts' `fixed_update` and collision hooks, every physics step's.
    pub fixed_scripts: Duration,
    /// Physics steps.
    pub physics: Duration,
    /// Clips (and their events' hooks), sprite sheet animations, particles.
    pub animation: Duration,
    /// Painting the frame (`GameRuntime::paint`): the render queue, and
    /// egui's shapes or the GPU renderer's frame; not the GPU's work.
    pub paint: Duration,
}

impl FrameTimes {
    /// The parts, named, in frame order: the tick's own (what else it did)
    /// among them.
    pub fn parts(&self) -> [(&'static str, Duration); 6] {
        let measured = self.scripts + self.fixed_scripts + self.physics + self.animation;
        [
            ("scripts", self.scripts),
            ("fixed scripts", self.fixed_scripts),
            ("physics", self.physics),
            ("animation", self.animation),
            ("other", self.tick.saturating_sub(measured)),
            ("paint", self.paint),
        ]
    }

    /// The tick and the painting.
    pub fn total(&self) -> Duration {
        self.tick + self.paint
    }
}

/// The last [`PROFILE_FRAMES`] frames' times, and, while scripts are
/// profiled, the last frame's time in each script file.
#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub(super) frames: VecDeque<FrameTimes>,
    pub(super) scripts: Vec<ScriptTime>,
}

impl Profile {
    pub(super) fn push(&mut self, frame: FrameTimes) {
        if self.frames.len() == PROFILE_FRAMES {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }

    /// The frames, oldest first.
    pub fn frames(&self) -> impl ExactSizeIterator<Item = &FrameTimes> {
        self.frames.iter()
    }

    pub fn last(&self) -> Option<&FrameTimes> {
        self.frames.back()
    }

    /// The average of the last `count` frames (fewer if there aren't as
    /// many).
    pub fn average(&self, count: usize) -> FrameTimes {
        let taken: Vec<&FrameTimes> = self.frames.iter().rev().take(count).collect();
        let n = taken.len().max(1) as u32;
        let sum = |part: fn(&FrameTimes) -> Duration| {
            taken.iter().map(|frame| part(frame)).sum::<Duration>() / n
        };
        FrameTimes {
            tick: sum(|frame| frame.tick),
            scripts: sum(|frame| frame.scripts),
            fixed_scripts: sum(|frame| frame.fixed_scripts),
            physics: sum(|frame| frame.physics),
            animation: sum(|frame| frame.animation),
            paint: sum(|frame| frame.paint),
        }
    }

    /// The last frame's time in each script file, the slowest first, while
    /// scripts are profiled (`GameRuntime::set_script_profiling`).
    pub fn scripts(&self) -> &[ScriptTime] {
        &self.scripts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_profiles_keep_the_last_frames_and_average_them() {
        let mut profile = Profile::default();
        for ms in 0..(PROFILE_FRAMES as u64 + 10) {
            profile.push(FrameTimes {
                tick: Duration::from_millis(ms),
                scripts: Duration::from_millis(ms / 2),
                ..Default::default()
            });
        }
        assert_eq!(profile.frames().len(), PROFILE_FRAMES);
        assert_eq!(
            profile.frames().next().unwrap().tick,
            Duration::from_millis(10)
        );
        let last = PROFILE_FRAMES as u64 + 9;
        assert_eq!(
            profile.average(2).tick,
            Duration::from_micros(last * 1000 - 500)
        );
        let parts = profile.last().unwrap().parts();
        assert_eq!(parts[0], ("scripts", Duration::from_millis(last / 2)));
        assert_eq!(parts[4].1, Duration::from_millis(last - last / 2), "other");
    }
}

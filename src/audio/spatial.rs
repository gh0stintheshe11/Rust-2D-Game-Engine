//! Sounds placed in the world: louder the nearer they are to the listener
//! (the middle of the camera's frame), quieter farther away, and panned to
//! the side they're on.
//!
//! The game works out a placed sound's left and right gains each frame
//! ([`gains`]) and the audio thread moves its gains there over
//! [`RAMP_SECONDS`], sample by sample, so a sound moving across the screen
//! glides from ear to ear without steps or clicks.

use rodio::source::SeekError;
use rodio::{ChannelCount, Sample, SampleRate, Source};
use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

/// Seconds a placed sound's gains take to go from silent to full, or back:
/// longer than a frame, so they move smoothly between the frames that set
/// them.
pub const RAMP_SECONDS: f32 = 0.05;

/// Where placed sounds are heard from: the middle of the camera's frame, in
/// the world, and the frame's width in world units, which says how far
/// sounds carry and how far to the side they pan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    pub position: (f32, f32),
    pub width: f32,
}

/// The left and right gains of a sound at `position`, heard by `listener`:
/// full at the listener, fading linearly to silence `max_distance` away
/// (twice the frame's width unless given); and panned by how far to the
/// side it is, the far ear's gain falling to half at the frame's edge and
/// to nothing a frame's width away, the near ear's staying whole. With
/// `panning` off (a mono output), both ears get the same; without a
/// listener (no camera), the sound plays as recorded.
pub fn gains(
    position: (f32, f32),
    max_distance: Option<f32>,
    listener: Option<Listener>,
    panning: bool,
) -> [f32; 2] {
    let Some(listener) = listener else {
        return [1.0, 1.0];
    };
    let (dx, dy) = (
        position.0 - listener.position.0,
        position.1 - listener.position.1,
    );
    let width = if listener.width.is_finite() {
        listener.width.max(0.0)
    } else {
        0.0
    };
    let reach = max_distance.unwrap_or(2.0 * width);
    let distance = dx.hypot(dy);
    let loudness = if reach > 0.0 {
        (1.0 - distance / reach).clamp(0.0, 1.0)
    } else if distance == 0.0 {
        1.0
    } else {
        0.0
    };
    let pan = if panning && width > 0.0 {
        (dx / width).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    if !(loudness.is_finite() && pan.is_finite()) {
        return [0.0, 0.0];
    }
    [
        loudness * (1.0 - pan).min(1.0),
        loudness * (1.0 + pan).min(1.0),
    ]
}

/// A placed sound's left and right gains, as the game last set them: where
/// the audio thread moves them to.
#[derive(Debug)]
pub(super) struct Pan {
    left: AtomicU32,
    right: AtomicU32,
}

impl Pan {
    pub(super) fn new(gains: [f32; 2]) -> Arc<Self> {
        Arc::new(Self {
            left: AtomicU32::new(gains[0].to_bits()),
            right: AtomicU32::new(gains[1].to_bits()),
        })
    }

    pub(super) fn set(&self, gains: [f32; 2]) {
        self.left.store(gains[0].to_bits(), Relaxed);
        self.right.store(gains[1].to_bits(), Relaxed);
    }

    pub(super) fn get(&self) -> [f32; 2] {
        [
            f32::from_bits(self.left.load(Relaxed)),
            f32::from_bits(self.right.load(Relaxed)),
        ]
    }
}

/// A source played at the left and right gains its [`Pan`] says: a mono
/// one spread over two channels, a stereo one balanced, one of more
/// channels at their average.
pub(super) struct Placed<S> {
    source: S,
    pan: Arc<Pan>,
    /// The gains now
    gains: [f32; 2],
    /// The source's channels (its first span's: decoded files keep theirs)
    channels: ChannelCount,
    /// The channel of the next sample out
    channel: u16,
    /// A mono sample, played on the left and then the right
    held: Sample,
}

impl<S: Source> Placed<S> {
    pub(super) fn new(source: S, pan: Arc<Pan>) -> Self {
        Self {
            gains: pan.get(),
            channels: source.channels(),
            source,
            pan,
            channel: 0,
            held: 0.0,
        }
    }

    fn is_mono(&self) -> bool {
        self.channels.get() == 1
    }

    /// Move the gains a frame's worth toward the pan's.
    fn ramp(&mut self) {
        let target = self.pan.get();
        if target == self.gains {
            return;
        }
        let step = 1.0 / (RAMP_SECONDS * self.source.sample_rate().get() as f32);
        for (gain, target) in self.gains.iter_mut().zip(target) {
            let distance = target - *gain;
            *gain = if distance.abs() <= step {
                target
            } else {
                *gain + step.copysign(distance)
            };
        }
    }
}

impl<S: Source> Iterator for Placed<S> {
    type Item = Sample;

    #[inline]
    fn next(&mut self) -> Option<Sample> {
        if self.channel == 0 {
            self.ramp();
        }
        let sample = if !self.is_mono() {
            self.source.next()?
        } else if self.channel == 0 {
            self.held = self.source.next()?;
            self.held
        } else {
            self.held
        };
        let gain = match (self.channels.get(), self.channel) {
            (1 | 2, 0) => self.gains[0],
            (1 | 2, _) => self.gains[1],
            _ => (self.gains[0] + self.gains[1]) / 2.0,
        };
        self.channel = (self.channel + 1) % self.channels().get();
        Some(sample * gain)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let (low, high) = self.source.size_hint();
        if self.is_mono() {
            let pending = usize::from(self.channel == 1);
            (
                low.saturating_mul(2) + pending,
                high.and_then(|high| high.checked_mul(2))
                    .map(|high| high + pending),
            )
        } else {
            (low, high)
        }
    }
}

impl<S: Source> Source for Placed<S> {
    fn current_span_len(&self) -> Option<usize> {
        let span = self.source.current_span_len()?;
        if self.is_mono() {
            Some(span * 2 + usize::from(self.channel == 1))
        } else {
            Some(span)
        }
    }

    fn channels(&self) -> ChannelCount {
        if self.is_mono() {
            NonZero::new(2).unwrap()
        } else {
            self.channels
        }
    }

    fn sample_rate(&self) -> SampleRate {
        self.source.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }

    fn try_seek(&mut self, position: Duration) -> Result<(), SeekError> {
        self.channel = 0;
        self.source.try_seek(position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTENER: Option<Listener> = Some(Listener {
        position: (500.0, 300.0),
        width: 1000.0,
    });

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5
    }

    #[test]
    fn test_gains_fade_with_distance_and_pan_to_the_side() {
        assert_eq!(gains((500.0, 300.0), None, LISTENER, true), [1.0, 1.0]);
        // At the frame's right edge: three quarters as loud, the left ear
        // half of that
        let edge = gains((1000.0, 300.0), None, LISTENER, true);
        assert!(close(edge, [0.375, 0.75]), "{:?}", edge);
        let left = gains((0.0, 300.0), None, LISTENER, true);
        assert!(close(left, [0.75, 0.375]), "{:?}", left);
        // Straight above: no pan
        let above = gains((500.0, -200.0), None, LISTENER, true);
        assert!(close(above, [0.75, 0.75]), "{:?}", above);
        // Two frame widths away, or farther: silent
        assert_eq!(gains((2500.0, 300.0), None, LISTENER, true), [0.0, 0.0]);
        assert_eq!(gains((9e9, 300.0), None, LISTENER, true), [0.0, 0.0]);
        // Carrying as far as it says
        let near = gains((600.0, 300.0), Some(200.0), LISTENER, true);
        assert!(close(near, [0.5 * 0.9, 0.5]), "{:?}", near);
        // A mono output: no pan; no camera: as recorded
        let mono = gains((1000.0, 300.0), None, LISTENER, false);
        assert!(close(mono, [0.75, 0.75]), "{:?}", mono);
        assert_eq!(gains((1e6, 0.0), None, None, true), [1.0, 1.0]);
        assert_eq!(gains((f32::NAN, 0.0), None, LISTENER, true), [0.0, 0.0]);
    }

    #[test]
    fn test_a_placed_mono_source_is_spread_and_glides() {
        let rate = NonZero::new(1000).unwrap();
        let one = NonZero::new(1).unwrap();
        let source = rodio::buffer::SamplesBuffer::new(one, rate, vec![1.0; 200]);
        let pan = Pan::new([1.0, 0.5]);
        let mut placed = Placed::new(source, Arc::clone(&pan));
        assert_eq!(placed.channels().get(), 2);
        assert_eq!(placed.size_hint().0, 400);
        assert_eq!(placed.next(), Some(1.0));
        assert_eq!(placed.next(), Some(0.5));
        // Moved: it takes RAMP_SECONDS to get from 1 to 0 (50 frames here)
        pan.set([0.0, 1.0]);
        let frames: Vec<Sample> = placed.by_ref().take(2 * 60).collect();
        assert!((frames[0] - 0.98).abs() < 1e-4, "{}", frames[0]);
        assert!((frames[1] - 0.52).abs() < 1e-4, "{}", frames[1]);
        assert_eq!(&frames[100..], &[0.0, 1.0].repeat(10));
        assert_eq!(placed.count(), 2 * (200 - 61));
    }
}

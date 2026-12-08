//! Easing: how a value goes from one place to another over time.

use std::f64::consts::PI;

/// How a value eases from where it starts to where it ends: a tween, or a
/// clip between two keyframes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Linear,
    QuadIn,
    QuadOut,
    QuadInOut,
    CubicIn,
    CubicOut,
    CubicInOut,
    SineIn,
    SineOut,
    SineInOut,
    BackIn,
    BackOut,
    ElasticOut,
    BounceOut,
}

/// Every ease, with the name scripts use for it.
pub const EASES: [(Ease, &str); 14] = [
    (Ease::Linear, "linear"),
    (Ease::QuadIn, "quad_in"),
    (Ease::QuadOut, "quad_out"),
    (Ease::QuadInOut, "quad_in_out"),
    (Ease::CubicIn, "cubic_in"),
    (Ease::CubicOut, "cubic_out"),
    (Ease::CubicInOut, "cubic_in_out"),
    (Ease::SineIn, "sine_in"),
    (Ease::SineOut, "sine_out"),
    (Ease::SineInOut, "sine_in_out"),
    (Ease::BackIn, "back_in"),
    (Ease::BackOut, "back_out"),
    (Ease::ElasticOut, "elastic_out"),
    (Ease::BounceOut, "bounce_out"),
];

impl Ease {
    /// The ease named `name`, as listed in [`EASES`].
    pub fn parse(name: &str) -> Option<Self> {
        EASES
            .iter()
            .find(|(_, candidate)| *candidate == name)
            .map(|(ease, _)| *ease)
    }

    /// How far along the value is, from 0 to 1, `t` into its time (also 0
    /// to 1). Back and elastic eases overshoot 1 on the way.
    pub fn apply(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        // easings.net's formulas
        const BACK: f64 = 1.70158;
        match self {
            Ease::Linear => t,
            Ease::QuadIn => t * t,
            Ease::QuadOut => 1.0 - (1.0 - t) * (1.0 - t),
            Ease::QuadInOut if t < 0.5 => 2.0 * t * t,
            Ease::QuadInOut => 1.0 - (-2.0 * t + 2.0).powi(2) / 2.0,
            Ease::CubicIn => t * t * t,
            Ease::CubicOut => 1.0 - (1.0 - t).powi(3),
            Ease::CubicInOut if t < 0.5 => 4.0 * t * t * t,
            Ease::CubicInOut => 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0,
            Ease::SineIn => 1.0 - (t * PI / 2.0).cos(),
            Ease::SineOut => (t * PI / 2.0).sin(),
            Ease::SineInOut => -((PI * t).cos() - 1.0) / 2.0,
            Ease::BackIn => (BACK + 1.0) * t * t * t - BACK * t * t,
            Ease::BackOut => {
                let u = t - 1.0;
                1.0 + (BACK + 1.0) * u * u * u + BACK * u * u
            }
            Ease::ElasticOut if t == 0.0 || t == 1.0 => t,
            Ease::ElasticOut => {
                2f64.powf(-10.0 * t) * ((t * 10.0 - 0.75) * (2.0 * PI / 3.0)).sin() + 1.0
            }
            Ease::BounceOut => bounce_out(t),
        }
    }
}

fn bounce_out(t: f64) -> f64 {
    const N: f64 = 7.5625;
    const D: f64 = 2.75;
    if t < 1.0 / D {
        N * t * t
    } else if t < 2.0 / D {
        let t = t - 1.5 / D;
        N * t * t + 0.75
    } else if t < 2.5 / D {
        let t = t - 2.25 / D;
        N * t * t + 0.9375
    } else {
        let t = t - 2.625 / D;
        N * t * t + 0.984375
    }
}

//! Speaker cabinets as impulse responses (IRs).
//!
//! The built-in cabinets are synthesised rather than recorded: an impulse
//! run through the filters that give a bass cabinet its sound (the
//! low-end resonance of the box, a speaker's mid bumps and dips, cone
//! break-up, a steep roll-off above a few kHz) plus a faint reflection off
//! the cabinet's baffle. They're built for the session's sample rate in
//! `prepare`, so they never need resampling.
//!
//! A user IR loaded from a file replaces them (see [`load_user_ir`]).

use crate::params::Cabinet;
use ichos::dsp::{Convolver, EqBand, EqShape};

/// Longest user IR kept, in seconds. Cabinet IRs are a few tens of ms; the
/// rest is usually room and only costs CPU.
pub const MAX_USER_IR_SECONDS: f64 = 0.5;

/// One filter in a cabinet's recipe.
#[derive(Clone, Copy)]
struct Stage(EqShape, f32, f32, f32);

/// The recipe of a built-in cabinet.
struct Recipe {
    stages: &'static [Stage],
    /// How many times the final low-pass is applied (12 dB/octave each).
    roll_off_hz: f32,
    roll_off_order: usize,
    /// Baffle reflection: delay in ms and level.
    reflection: (f32, f32),
}

use EqShape::{Bell, HighPass, Notch};

const FOUR_TEN: Recipe = Recipe {
    stages: &[
        Stage(HighPass, 55.0, 1.2, 0.0),
        Stage(Bell, 110.0, 1.0, 2.5),
        Stage(Bell, 600.0, 0.9, -3.0),
        Stage(Bell, 2_400.0, 2.0, 4.5),
        Stage(Notch, 6_800.0, 4.0, 0.0),
    ],
    roll_off_hz: 5_500.0,
    roll_off_order: 3,
    reflection: (0.45, 0.22),
};

const EIGHT_TEN: Recipe = Recipe {
    stages: &[
        Stage(HighPass, 45.0, 1.3, 0.0),
        Stage(Bell, 90.0, 0.8, 3.0),
        Stage(Bell, 320.0, 1.2, 2.0),
        Stage(Bell, 900.0, 1.0, -2.0),
        Stage(Bell, 2_000.0, 1.6, 3.0),
    ],
    roll_off_hz: 4_500.0,
    roll_off_order: 3,
    reflection: (0.8, 0.3),
};

const ONE_FIFTEEN: Recipe = Recipe {
    stages: &[
        Stage(HighPass, 40.0, 1.0, 0.0),
        Stage(HighPass, 36.0, 0.707, 0.0),
        Stage(Bell, 80.0, 1.0, 4.0),
        Stage(Bell, 500.0, 1.0, -2.5),
        Stage(Bell, 1_400.0, 1.5, 2.0),
        Stage(Notch, 3_600.0, 3.0, 0.0),
    ],
    roll_off_hz: 2_800.0,
    roll_off_order: 3,
    reflection: (1.1, 0.18),
};

const TWO_TWELVE: Recipe = Recipe {
    stages: &[
        Stage(HighPass, 60.0, 1.1, 0.0),
        Stage(Bell, 130.0, 1.2, 1.5),
        Stage(Bell, 800.0, 1.0, 2.5),
        Stage(Bell, 1_800.0, 2.5, 3.5),
        Stage(Notch, 5_000.0, 5.0, 0.0),
    ],
    roll_off_hz: 4_200.0,
    roll_off_order: 3,
    reflection: (0.6, 0.2),
};

fn recipe(cab: Cabinet) -> &'static Recipe {
    match cab {
        Cabinet::FourTen | Cabinet::User => &FOUR_TEN,
        Cabinet::EightTen => &EIGHT_TEN,
        Cabinet::OneFifteen => &ONE_FIFTEEN,
        Cabinet::TwoTwelve => &TWO_TWELVE,
    }
}

/// The magnitude of `ir`'s response at `hz`.
pub fn magnitude_at(ir: &[f32], hz: f32, sample_rate: f64) -> f32 {
    let w = std::f64::consts::TAU * f64::from(hz) / sample_rate;
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (n, &h) in ir.iter().enumerate() {
        let a = w * n as f64;
        re += f64::from(h) * a.cos();
        im -= f64::from(h) * a.sin();
    }
    (re * re + im * im).sqrt() as f32
}

/// Scales `ir` so the cabinet passes 400 Hz (the heart of a bass tone) at
/// unity gain, so switching cabinets changes the colour, not the level.
fn normalize(ir: &mut [f32], sample_rate: f64) {
    let m = magnitude_at(ir, 400.0, sample_rate);
    if m > 1e-9 {
        ir.iter_mut().for_each(|s| *s /= m);
    }
}

/// The IR of a built-in cabinet at `sample_rate`. Allocates.
pub fn built_in_ir(cab: Cabinet, sample_rate: f64) -> Vec<f32> {
    let r = recipe(cab);
    let len = (0.04 * sample_rate).round() as usize;
    let mut bands: Vec<EqBand> = r
        .stages
        .iter()
        .map(|&Stage(shape, hz, q, db)| {
            let mut b = EqBand::new();
            b.set(shape, hz, q, db, sample_rate);
            b
        })
        .collect();
    for _ in 0..r.roll_off_order {
        let mut b = EqBand::new();
        b.set(EqShape::LowPass, r.roll_off_hz, 0.707, 0.0, sample_rate);
        bands.push(b);
    }
    let delay = (r.reflection.0 * 0.001 * sample_rate as f32).round() as usize;
    let mut ir: Vec<f32> = (0..len)
        .map(|n| {
            let mut x = if n == 0 { 1.0 } else { 0.0 };
            if n == delay {
                x += r.reflection.1;
            }
            bands.iter_mut().fold(x, |x, b| b.process(x))
        })
        .collect();
    // fade the last third out so the cut-off doesn't click
    let fade_from = len * 2 / 3;
    for (n, s) in ir.iter_mut().enumerate().skip(fade_from) {
        let t = (n - fade_from) as f32 / (len - fade_from) as f32;
        *s *= 0.5 * (1.0 + (std::f32::consts::PI * t).cos());
    }
    normalize(&mut ir, sample_rate);
    ir
}

/// A convolver for a built-in cabinet. Allocates.
pub fn built_in(cab: Cabinet, sample_rate: f64) -> Convolver {
    Convolver::new(&[built_in_ir(cab, sample_rate)]).expect("a built-in IR is never empty")
}

/// Reads an IR file, resampled to `sample_rate`, as a mono convolver: the
/// channels are averaged, it's trimmed to [`MAX_USER_IR_SECONDS`] and
/// normalised like the built-in cabinets. Allocates; runs on the loader's
/// thread.
pub fn load_user_ir(path: &std::path::Path, sample_rate: u32) -> Result<Convolver, String> {
    let data = ichos::io::read_impulse_response(path, sample_rate).map_err(|e| e.to_string())?;
    let channels = &data.channels;
    if channels.is_empty() || channels[0].is_empty() {
        return Err("the file has no audio".into());
    }
    let max = (MAX_USER_IR_SECONDS * f64::from(sample_rate)) as usize;
    let len = channels[0].len().min(max);
    let scale = 1.0 / channels.len() as f32;
    let mut ir: Vec<f32> = (0..len)
        .map(|i| channels.iter().map(|c| c[i]).sum::<f32>() * scale)
        .collect();
    normalize(&mut ir, f64::from(sample_rate));
    Convolver::new(&[ir]).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_cabinets_sound_like_bass_cabinets() {
        let sr = 48_000.0;
        for cab in Cabinet::BUILT_IN {
            let ir = built_in_ir(cab, sr);
            assert!(ir.iter().all(|s| s.is_finite()));
            let at = |hz| 20.0 * magnitude_at(&ir, hz, sr).log10();
            assert!((at(400.0)).abs() < 0.01, "{cab:?} isn't normalised");
            // rolls off hard above the speaker's range…
            assert!(
                at(10_000.0) < -20.0,
                "{cab:?}: {} dB at 10 kHz",
                at(10_000.0)
            );
            // …and below the box's resonance
            assert!(at(20.0) < -10.0, "{cab:?}: {} dB at 20 Hz", at(20.0));
            // but keeps the bass
            assert!(at(100.0) > -6.0, "{cab:?}: {} dB at 100 Hz", at(100.0));
        }
    }

    #[test]
    fn the_fifteen_is_darker_than_the_tens() {
        let sr = 48_000.0;
        let at = |cab, hz| magnitude_at(&built_in_ir(cab, sr), hz, sr);
        assert!(at(Cabinet::OneFifteen, 4_000.0) < at(Cabinet::FourTen, 4_000.0));
    }
}

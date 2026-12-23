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
//! Ichos's [`CabinetStage`] plays them and fades between them.

use crate::params::Cabinet;
use ichos::dsp::fx::{CabinetIr, CabinetStage, IrLevel, IrOptions};
use ichos::dsp::{EqBand, EqShape};

/// Longest user IR kept, in seconds. Cabinet IRs are a few tens of ms; the
/// rest is usually room and only costs CPU.
pub const MAX_USER_IR_SECONDS: f32 = 0.5;

/// The stage's slot for the user's IR, after the built-in ones.
pub const USER: usize = Cabinet::BUILT_IN.len();
/// Cabinet changes crossfade over this long.
const FADE_MS: f32 = 30.0;

/// Every cabinet passes 400 Hz (the heart of a bass tone) at unity gain, so
/// switching between them changes the colour, not the level.
const OPTIONS: IrOptions = IrOptions {
    level: IrLevel::UnityAt(400.0),
    max_seconds: Some(MAX_USER_IR_SECONDS),
};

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

/// The IR of a built-in cabinet at `sample_rate`, before levelling. Allocates.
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
    ir
}

/// The cabinet section: every built-in cabinet, and an empty slot for the
/// user's. Allocates.
pub fn stage(sample_rate: f64) -> CabinetStage {
    let mut slots: Vec<Option<CabinetIr>> = Cabinet::BUILT_IN
        .iter()
        .map(|&cab| CabinetIr::new(&[built_in_ir(cab, sample_rate)], sample_rate, &OPTIONS).ok())
        .collect();
    slots.push(None);
    let mut stage = CabinetStage::new(slots, sample_rate);
    stage.set_fade_ms(FADE_MS);
    stage
}

/// The slot that plays for `cab`: the first cabinet stands in for a user IR
/// that isn't loaded.
pub fn slot(cab: Cabinet, stage: &CabinetStage) -> usize {
    match cab {
        Cabinet::User if stage.is_loaded(USER) => USER,
        Cabinet::User => 0,
        cab => cab as usize,
    }
}

/// Reads an IR file, resampled to `sample_rate`, mixed to mono, trimmed to
/// [`MAX_USER_IR_SECONDS`] and levelled like the built-in cabinets.
/// Allocates; runs on the loader's thread.
pub fn load_user_ir(path: &std::path::Path, sample_rate: u32) -> Result<CabinetIr, String> {
    let data = ichos::io::read_impulse_response(path, sample_rate).map_err(|e| e.to_string())?;
    CabinetIr::new(&data.channels, f64::from(sample_rate), &OPTIONS).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ichos::dsp::fx::ir_response;

    /// The gain at `hz` against that at 400 Hz.
    fn relative(ir: &[f32], hz: f32, sr: f64) -> f32 {
        ir_response(ir, hz, sr) / ir_response(ir, 400.0, sr)
    }

    #[test]
    fn built_in_cabinets_sound_like_bass_cabinets() {
        let sr = 48_000.0;
        for cab in Cabinet::BUILT_IN {
            let ir = built_in_ir(cab, sr);
            assert!(ir.iter().all(|s| s.is_finite()));
            let at = |hz| 20.0 * relative(&ir, hz, sr).log10();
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
        let at = |cab, hz| relative(&built_in_ir(cab, sr), hz, sr);
        assert!(at(Cabinet::OneFifteen, 4_000.0) < at(Cabinet::FourTen, 4_000.0));
    }

    #[test]
    fn a_missing_user_ir_falls_back_to_the_first_cabinet() {
        let mut stage = stage(48_000.0);
        assert_eq!(slot(Cabinet::User, &stage), 0);
        assert_eq!(slot(Cabinet::TwoTwelve, &stage), 3);
        let ir = CabinetIr::new(&[[1.0f32]], 48_000.0, &OPTIONS).unwrap();
        assert!(stage.load(USER, ir).is_none());
        assert_eq!(slot(Cabinet::User, &stage), USER);
    }
}

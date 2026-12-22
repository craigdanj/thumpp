//! The drive stage. For Tube, Grit and Fuzz it only sees the band above
//! the crossover: the lows bypass it, so the bass stays solid however hard
//! the top is pushed. DI feeds it the full range and finishes with a
//! speaker-sim filter, like a tube preamp in a DI box.
//!
//! The clipper runs at 4× the sample rate (linear-phase, so the latency is
//! a whole number of samples the clean bands can be delayed by to line up).

use crate::params::Voicing;
use ichos::dsp::{Curve, EqBand, EqShape, FilterMode, Oversampler, Phase, Saturator, Svf};

pub const FACTOR: usize = 4;

/// Where the presence shelf starts, in Hz.
const PRESENCE_HZ: f32 = 2_500.0;
/// DI's speaker sim: low cut and high roll-off, in Hz.
const SPEAKER_LOW_HZ: f32 = 40.0;
const SPEAKER_HIGH_HZ: f32 = 5_000.0;

#[derive(Debug, Clone)]
pub struct Drive {
    oversampler: Oversampler,
    saturator: Saturator,
    /// Shapes what goes into the clipper (a mid push for Grit and Fuzz).
    pre: EqBand,
    /// Lifts the upper mids and treble of the driven sound.
    presence: EqBand,
    /// Tames the fizz coming out.
    tone: Svf,
    /// DI's speaker sim: a resonant roll-off up top, a DC/rumble cut below.
    speaker_low: EqBand,
    speaker_high: EqBand,
    voicing: Voicing,
    tone_hz: f32,
    presence_db: f32,
    sample_rate: f64,
    /// Extra gain the voicing puts in front of the clipper.
    boost: f32,
}

impl Drive {
    /// Allocates.
    pub fn new(sample_rate: f64) -> Self {
        let mut saturator = Saturator::new(Curve::Tube);
        saturator.set_sample_rate(sample_rate * FACTOR as f64);
        // already oversampled; anti-derivative anti-aliasing would add a
        // fractional delay the clean bands can't match
        saturator.set_antialiasing(false);
        let mut d = Self {
            oversampler: Oversampler::new(FACTOR, FACTOR, Phase::Linear),
            saturator,
            pre: EqBand::new(),
            presence: EqBand::new(),
            tone: Svf::new(FilterMode::LowPass),
            speaker_low: EqBand::new(),
            speaker_high: EqBand::new(),
            voicing: Voicing::Grit,
            tone_hz: f32::NAN,
            presence_db: f32::NAN,
            sample_rate,
            boost: 1.0,
        };
        d.set_voicing(Voicing::Tube);
        d.set_presence(0.0);
        d.speaker_low
            .set(EqShape::HighPass, SPEAKER_LOW_HZ, 0.707, 0.0, sample_rate);
        d.speaker_high
            .set(EqShape::LowPass, SPEAKER_HIGH_HZ, 0.9, 0.0, sample_rate);
        d
    }

    /// Whether the voicing drives the full range instead of the highs.
    pub fn full_range(voicing: Voicing) -> bool {
        voicing == Voicing::Di
    }

    /// Delay in samples at the base rate.
    pub fn latency(&self) -> usize {
        self.oversampler.latency()
    }

    pub fn set_voicing(&mut self, voicing: Voicing) {
        if voicing == self.voicing {
            return;
        }
        self.voicing = voicing;
        let sr = self.sample_rate;
        let (curve, boost) = match voicing {
            Voicing::Tube => {
                self.pre.set(EqShape::Bell, 500.0, 0.7, 1.5, sr);
                (Curve::Tube, 1.0)
            }
            Voicing::Grit => {
                self.pre.set(EqShape::Bell, 1_200.0, 0.8, 6.0, sr);
                (Curve::Soft, 1.5)
            }
            Voicing::Fuzz => {
                self.pre.set(EqShape::Bell, 800.0, 0.6, 4.0, sr);
                (Curve::Hard, 4.0)
            }
            Voicing::Di => {
                // scoop the low mids going in: the clipper works on the lows
                // and the top, and the mids stay clear of mud
                self.pre.set(EqShape::Bell, 500.0, 0.7, -4.0, sr);
                (Curve::Tube, 1.2)
            }
        };
        self.saturator.set_curve(curve);
        self.boost = boost;
    }

    pub fn set_tone(&mut self, hz: f32) {
        if hz != self.tone_hz {
            self.tone_hz = hz;
            self.tone.set(hz, 0.707, self.sample_rate);
        }
    }

    pub fn set_presence(&mut self, db: f32) {
        if db != self.presence_db {
            self.presence_db = db;
            self.presence
                .set(EqShape::HighShelf, PRESENCE_HZ, 0.7, db, self.sample_rate);
        }
    }

    pub fn reset(&mut self) {
        self.oversampler.reset();
        self.saturator.reset();
        self.pre.reset();
        self.presence.reset();
        self.tone.reset();
        self.speaker_low.reset();
        self.speaker_high.reset();
    }

    /// One sample through the drive, `drive` as a linear gain.
    #[inline]
    pub fn process(&mut self, x: f32, drive: f32) -> f32 {
        let pushed = self.pre.process(x) * self.boost;
        self.saturator.set_drive(drive);
        let saturator = &mut self.saturator;
        let y = self.oversampler.process(pushed, |s| saturator.process(s));
        let y = self.tone.process(self.presence.process(y));
        if self.voicing == Voicing::Di {
            self.speaker_high.process(self.speaker_low.process(y))
        } else {
            y
        }
    }
}

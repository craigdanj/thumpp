//! A noise gate for bass: opens fast enough for staccato and slap, holds
//! briefly so a note's decay isn't chopped, and closes 6 dB below where it
//! opened so it doesn't chatter on a note hovering at the threshold.

/// How far below the threshold the gate closes again, in dB.
const HYSTERESIS_DB: f32 = 6.0;
/// How long the gate stays open after the level drops, in seconds.
const HOLD_S: f32 = 0.02;
/// How fast it opens, in seconds.
const OPEN_S: f32 = 0.0005;

fn coef(seconds: f32, sample_rate: f32) -> f32 {
    if seconds <= 0.0 {
        0.0
    } else {
        (-1.0 / (seconds * sample_rate)).exp()
    }
}

#[derive(Debug, Clone)]
pub struct Gate {
    sample_rate: f32,
    /// Level the gate opens at, as a linear amplitude.
    open_at: f32,
    close_at: f32,
    /// Peak follower.
    env: f32,
    env_release: f32,
    open: bool,
    hold: usize,
    hold_samples: usize,
    gain: f32,
    open_coef: f32,
    close_coef: f32,
}

impl Gate {
    pub fn new(sample_rate: f32) -> Self {
        let mut g = Self {
            sample_rate,
            open_at: 0.0,
            close_at: 0.0,
            env: 0.0,
            env_release: coef(0.005, sample_rate),
            open: false,
            hold: 0,
            hold_samples: (HOLD_S * sample_rate) as usize,
            gain: 0.0,
            open_coef: coef(OPEN_S, sample_rate),
            close_coef: 0.0,
        };
        g.set(-65.0, 80.0);
        g
    }

    /// Threshold in dBFS and release (how long it takes to close) in ms.
    pub fn set(&mut self, threshold_db: f32, release_ms: f32) {
        self.open_at = 10f32.powf(threshold_db / 20.0);
        self.close_at = 10f32.powf((threshold_db - HYSTERESIS_DB) / 20.0);
        // the gain falls 60 dB in about the release time
        self.close_coef = coef(release_ms * 0.001 / 6.9, self.sample_rate);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
        self.open = false;
        self.hold = 0;
        self.gain = 0.0;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let level = x.abs();
        self.env = if level > self.env {
            level
        } else {
            level + (self.env - level) * self.env_release
        };
        if self.env >= self.open_at {
            self.open = true;
            self.hold = self.hold_samples;
        } else if self.env < self.close_at {
            if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.open = false;
            }
        }
        let (target, c) = if self.open {
            (1.0, self.open_coef)
        } else {
            (0.0, self.close_coef)
        };
        self.gain = target + (self.gain - target) * c;
        x * self.gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silences_quiet_noise_and_passes_notes() {
        let mut g = Gate::new(48_000.0);
        g.set(-50.0, 50.0);
        // -70 dB hiss stays out
        let quiet: f32 = (0..4_800)
            .map(|i| g.process(0.000_3 * if i % 2 == 0 { 1.0 } else { -1.0 }))
            .map(f32::abs)
            .fold(0.0, f32::max);
        assert!(quiet < 1e-5, "{quiet}");
        // a -10 dB note gets through almost at once
        let mut out = 0.0;
        for i in 0..480 {
            out = g.process(0.3 * (i as f32 * 0.05).sin());
        }
        assert!(g.is_open());
        assert!(out.abs() > 0.0);
    }
}

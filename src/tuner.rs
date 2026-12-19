//! Pitch detection for the tuner, run on the editor's thread.
//!
//! The YIN method: find the lag at which the signal best matches a shifted
//! copy of itself. Bass fundamentals sit between about 30 Hz (a 5-string's
//! low B) and a few hundred Hz, so the signal is first averaged down 4× to
//! keep the search cheap.

/// Lowest and highest pitch the tuner looks for.
pub const MIN_HZ: f32 = 25.0;
pub const MAX_HZ: f32 = 500.0;
/// Decimation before the search.
const DECIMATE: usize = 4;
/// How clear the match must be (lower is stricter).
const THRESHOLD: f32 = 0.15;
/// Below this RMS there's nothing to tune.
const MIN_RMS: f32 = 0.002;

/// Collects the tap's samples and works out their pitch.
#[derive(Debug, Clone)]
pub struct PitchDetector {
    /// The last few thousand decimated samples, oldest first.
    history: Vec<f32>,
    len: usize,
    acc: f32,
    count: usize,
    diff: Vec<f32>,
}

impl PitchDetector {
    /// Keeps enough history for [`MIN_HZ`] at sample rates up to 192 kHz.
    pub fn new() -> Self {
        let len = 4096;
        Self {
            history: Vec::with_capacity(len * 2),
            len,
            acc: 0.0,
            count: 0,
            diff: Vec::new(),
        }
    }

    pub fn push(&mut self, x: f32) {
        self.acc += x;
        self.count += 1;
        if self.count == DECIMATE {
            self.history.push(self.acc / DECIMATE as f32);
            self.acc = 0.0;
            self.count = 0;
            if self.history.len() >= self.len * 2 {
                self.history.drain(..self.len);
            }
        }
    }

    /// The pitch of the recent signal in Hz, if it has a clear one.
    pub fn detect(&mut self, sample_rate: f32) -> Option<f32> {
        let sr = sample_rate / DECIMATE as f32;
        let tau_min = (sr / MAX_HZ).floor() as usize;
        let tau_max = (sr / MIN_HZ).ceil() as usize;
        // two of the longest periods: enough to compare a period with the next
        let window = tau_max;
        let need = window + tau_max + 2;
        if self.history.len() < need {
            return None;
        }
        let x = &self.history[self.history.len() - need..];
        let rms = (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt();
        if rms < MIN_RMS {
            return None;
        }
        // difference function, then cumulative-mean normalised
        self.diff.clear();
        self.diff.resize(tau_max + 2, 0.0);
        for (tau, out) in self.diff.iter_mut().enumerate().skip(1) {
            *out = x[..window]
                .iter()
                .zip(&x[tau..tau + window])
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
        }
        self.diff[0] = 1.0;
        let mut running = 0.0;
        for tau in 1..=tau_max + 1 {
            running += self.diff[tau];
            self.diff[tau] = if running > 0.0 {
                self.diff[tau] * tau as f32 / running
            } else {
                1.0
            };
        }
        // the first dip under the threshold, followed to its bottom
        let mut tau = tau_min.max(2);
        while tau < tau_max {
            if self.diff[tau] < THRESHOLD {
                while tau + 1 < tau_max && self.diff[tau + 1] < self.diff[tau] {
                    tau += 1;
                }
                break;
            }
            tau += 1;
        }
        if tau >= tau_max {
            return None;
        }
        // parabolic interpolation between lags
        let (a, b, c) = (self.diff[tau - 1], self.diff[tau], self.diff[tau + 1]);
        let denom = a - 2.0 * b + c;
        let shift = if denom.abs() > 1e-12 {
            0.5 * (a - c) / denom
        } else {
            0.0
        };
        let hz = sr / (tau as f32 + shift);
        (MIN_HZ..=MAX_HZ).contains(&hz).then_some(hz)
    }
}

impl Default for PitchDetector {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect(hz: f32, sr: f32) -> Option<f32> {
        let mut d = PitchDetector::new();
        for i in 0..(sr as usize / 2) {
            let t = i as f32 / sr;
            // a bass-like tone: strong second harmonic
            let s = 0.3 * (std::f32::consts::TAU * hz * t).sin()
                + 0.25 * (std::f32::consts::TAU * 2.0 * hz * t).sin()
                + 0.1 * (std::f32::consts::TAU * 3.0 * hz * t).sin();
            d.push(s);
        }
        d.detect(sr)
    }

    #[test]
    fn finds_the_open_strings() {
        // B0, E1, A1, D2, G2, C3
        for hz in [30.87, 41.20, 55.0, 73.42, 98.0, 130.81] {
            for sr in [44_100.0, 48_000.0, 96_000.0] {
                let got = detect(hz, sr).unwrap_or_else(|| panic!("no pitch for {hz} at {sr}"));
                let cents = 1200.0 * (got / hz).log2();
                assert!(cents.abs() < 3.0, "{hz} Hz at {sr}: got {got} ({cents} ct)");
            }
        }
    }

    #[test]
    fn silence_has_no_pitch() {
        let mut d = PitchDetector::new();
        for _ in 0..48_000 {
            d.push(0.0);
        }
        assert_eq!(d.detect(48_000.0), None);
    }
}

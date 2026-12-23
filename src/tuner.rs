//! The tuner's pitch detector, run on the editor's thread.

use ichos::dsp::PitchDetector;

/// Lowest and highest pitch the tuner looks for. A 5-string's low B is about
/// 31 Hz.
pub const MIN_HZ: f32 = 25.0;
pub const MAX_HZ: f32 = 500.0;

/// A detector for a bass at `sample_rate`.
pub fn detector(sample_rate: f32) -> PitchDetector {
    let mut detector = PitchDetector::new(f64::from(sample_rate), MIN_HZ, MAX_HZ);
    detector.set_min_level_db(-54.0);
    detector
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect(hz: f32, sr: f32) -> Option<f32> {
        let mut d = detector(sr);
        for i in 0..(sr as usize / 2) {
            let t = i as f32 / sr;
            // a bass-like tone: strong second harmonic
            let s = 0.3 * (std::f32::consts::TAU * hz * t).sin()
                + 0.25 * (std::f32::consts::TAU * 2.0 * hz * t).sin()
                + 0.1 * (std::f32::consts::TAU * 3.0 * hz * t).sin();
            d.push(s);
        }
        d.detect()
    }

    #[test]
    fn finds_the_open_strings() {
        // B0, E1, A1, D2, G2, C3
        for hz in [30.87, 41.20, 55.0, 73.42, 98.0, 130.81] {
            for sr in [44_100.0, 48_000.0, 96_000.0] {
                let got = detect(hz, sr).unwrap_or_else(|| panic!("no pitch for {hz} at {sr}"));
                let cents = 1200.0 * (got / hz).log2();
                assert!(cents.abs() < 1.0, "{hz} Hz at {sr}: got {got} ({cents} ct)");
            }
        }
    }
}

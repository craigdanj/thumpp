//! A 4th-order Linkwitz-Riley crossover: two cascaded Butterworth sections
//! per side. Its low and high outputs add back up to a flat magnitude (an
//! allpass), so splitting the bass, distorting only the top and summing
//! again keeps the low end as solid as the dry signal.

use ichos::dsp::{FilterMode, Svf};

const BUTTERWORTH_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

#[derive(Debug, Clone)]
pub struct Crossover {
    low: [Svf; 2],
    high: [Svf; 2],
    hz: f32,
}

impl Default for Crossover {
    fn default() -> Self {
        Self {
            low: [Svf::new(FilterMode::LowPass), Svf::new(FilterMode::LowPass)],
            high: [
                Svf::new(FilterMode::HighPass),
                Svf::new(FilterMode::HighPass),
            ],
            hz: f32::NAN,
        }
    }
}

impl Crossover {
    pub fn set(&mut self, hz: f32, sample_rate: f64) {
        if hz == self.hz {
            return;
        }
        self.hz = hz;
        for f in self.low.iter_mut().chain(&mut self.high) {
            f.set(hz, BUTTERWORTH_Q, sample_rate);
        }
    }

    pub fn reset(&mut self) {
        self.low
            .iter_mut()
            .chain(&mut self.high)
            .for_each(Svf::reset);
    }

    /// Returns `(low, high)`.
    #[inline]
    pub fn split(&mut self, x: f32) -> (f32, f32) {
        let low = self.low[0].process(x);
        let low = self.low[1].process(low);
        let high = self.high[0].process(x);
        let high = self.high[1].process(high);
        (low, high)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bands' sum has the same level as the input at every frequency.
    #[test]
    fn bands_sum_flat() {
        let sr = 48_000.0;
        for hz in [40.0f32, 100.0, 150.0, 300.0, 1_000.0, 5_000.0] {
            let mut x = Crossover::default();
            x.set(150.0, sr);
            let n = 48_000;
            let (mut e_in, mut e_out) = (0.0f64, 0.0f64);
            for i in 0..n {
                let s = (std::f32::consts::TAU * hz * i as f32 / sr as f32).sin();
                let (l, h) = x.split(s);
                if i > n / 2 {
                    e_in += f64::from(s * s);
                    e_out += f64::from((l + h) * (l + h));
                }
            }
            let db = 10.0 * (e_out / e_in).log10();
            assert!(db.abs() < 0.2, "{hz} Hz: {db} dB");
        }
    }
}

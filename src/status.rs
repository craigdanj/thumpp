//! What the audio thread shows the panel: levels, gain reduction, the
//! gate's state and the sample rate. Plain atomics, so neither side waits.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

#[derive(Debug, Default)]
struct AtomicF32(AtomicU32);

impl AtomicF32 {
    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
    fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Relaxed);
    }
    /// Keeps the largest value until the panel takes it.
    fn raise(&self, v: f32) {
        if v > self.get() {
            self.set(v);
        }
    }
    fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Relaxed))
    }
}

#[derive(Debug, Default)]
pub struct Status {
    input_peak: AtomicF32,
    output_peak: AtomicF32,
    gain_reduction: AtomicF32,
    gate_open: AtomicBool,
    sample_rate: AtomicF32,
}

impl Status {
    pub fn set_levels(&self, input: f32, output: f32) {
        self.input_peak.raise(input);
        self.output_peak.raise(output);
    }

    /// Peak input and output since the last call, linear.
    pub fn take_levels(&self) -> (f32, f32) {
        (self.input_peak.take(), self.output_peak.take())
    }

    pub fn set_dynamics(&self, gain_reduction_db: f32, gate_open: bool) {
        self.gain_reduction.set(gain_reduction_db);
        self.gate_open.store(gate_open, Relaxed);
    }

    /// Compressor gain reduction in dB (0 or below).
    pub fn gain_reduction_db(&self) -> f32 {
        self.gain_reduction.get()
    }

    pub fn gate_open(&self) -> bool {
        self.gate_open.load(Relaxed)
    }

    pub fn set_sample_rate(&self, sr: f32) {
        self.sample_rate.set(sr);
    }

    /// 0 before the first `prepare`.
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate.get()
    }
}

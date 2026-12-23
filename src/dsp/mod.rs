//! The amp's signal chain, mono:
//!
//! input gain → noise gate → compressor → drive (highs only, above the
//! crossover; the full range for the DI voicing) → EQ → cabinet, blended with the direct (DI) signal → output.
//!
//! Every section's on/off switch crossfades over a few ms so it never
//! clicks, and the chain always delays by the drive's latency (on or off),
//! so the latency the host compensates for never changes.

pub mod cab;
pub mod crossover;
pub mod drive;

use crate::params::{BassParams, Cabinet};
use crossover::Crossover;
use drive::Drive;
use ichos::dsp::{Compressor, Convolver, EqBand, EqShape, Gate, Smoother, db_to_gain};

/// The chain works through the block in pieces this long.
pub const CHUNK: usize = 128;
/// Cabinet changes crossfade over this long, in seconds.
const CAB_FADE_S: f64 = 0.03;
/// Section switches and gain changes glide over this long, in ms.
const GLIDE_MS: f32 = 15.0;

/// A fixed delay of a few samples.
#[derive(Debug, Clone)]
struct Delay {
    buf: Vec<f32>,
    pos: usize,
}

impl Delay {
    fn new(samples: usize) -> Self {
        Self {
            buf: vec![0.0; samples],
            pos: 0,
        }
    }
    fn reset(&mut self) {
        self.buf.fill(0.0);
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        if self.buf.is_empty() {
            return x;
        }
        let y = self.buf[self.pos];
        self.buf[self.pos] = x;
        self.pos = (self.pos + 1) % self.buf.len();
        y
    }
}

/// Which convolver the cabinet section is playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    BuiltIn(usize),
    User,
    /// A user IR that's been replaced, fading out.
    Retiring,
}

/// The cabinets, and the crossfade between them.
pub struct CabRack {
    built_in: Vec<Convolver>,
    user: Option<Convolver>,
    retiring: Option<Convolver>,
    current: Slot,
    from: Option<Slot>,
    fade: usize,
    fade_len: usize,
    /// A user IR that arrived mid-fade, waiting its turn.
    pending: Option<Convolver>,
    /// Replaced user IRs, for the loader's thread to free.
    retired: Option<Convolver>,
    scratch: [f32; CHUNK],
}

impl CabRack {
    fn new(sample_rate: f64, user: Option<Convolver>) -> Self {
        Self {
            built_in: Cabinet::BUILT_IN
                .iter()
                .map(|&c| cab::built_in(c, sample_rate))
                .collect(),
            user,
            retiring: None,
            current: Slot::BuiltIn(0),
            from: None,
            fade: 0,
            fade_len: (CAB_FADE_S * sample_rate) as usize,
            pending: None,
            retired: None,
            scratch: [0.0; CHUNK],
        }
    }

    fn get(&mut self, slot: Slot) -> Option<&mut Convolver> {
        match slot {
            Slot::BuiltIn(i) => self.built_in.get_mut(i),
            Slot::User => self.user.as_mut(),
            Slot::Retiring => self.retiring.as_mut(),
        }
    }

    pub fn has_user(&self) -> bool {
        self.user.is_some()
    }

    /// Takes a newly loaded user IR (it fades in if it's playing).
    pub fn set_user(&mut self, ir: Convolver) {
        self.pending = Some(ir);
    }

    /// A replaced user IR, to free off the audio thread.
    pub fn take_retired(&mut self) -> Option<Convolver> {
        self.retired.take()
    }

    fn start_fade(&mut self, to: Slot) {
        self.from = Some(self.current);
        self.current = to;
        self.fade = 0;
        if let Some(c) = self.get(to) {
            c.reset();
        }
    }

    /// Switches to `cab` (fading) once any fade in progress is done.
    fn select(&mut self, cab: Cabinet) {
        if self.from.is_some() {
            return;
        }
        if self.retired.is_none()
            && let Some(ir) = self.pending.take()
        {
            let old = self.user.replace(ir);
            if self.current == Slot::User {
                self.retiring = old;
                self.current = Slot::Retiring;
                self.start_fade(Slot::User);
                return;
            }
            self.retired = old;
        }
        let want = match cab {
            Cabinet::User if self.user.is_some() => Slot::User,
            Cabinet::User => Slot::BuiltIn(0),
            c => Slot::BuiltIn(c as usize),
        };
        if want != self.current {
            self.start_fade(want);
        }
    }

    fn reset(&mut self) {
        self.built_in.iter_mut().for_each(Convolver::reset);
        if let Some(u) = &mut self.user {
            u.reset();
        }
        if let Some(r) = self.retiring.take() {
            self.retired = Some(r);
        }
        if self.current == Slot::Retiring {
            self.current = Slot::User;
        }
        self.from = None;
    }

    /// Convolves `input` into `out` (both one chunk long).
    fn process(&mut self, input: &[f32], out: &mut [f32]) {
        let n = input.len();
        match self.get(self.current) {
            Some(c) => c.process(input, &mut [&mut out[..n]]),
            None => out[..n].copy_from_slice(input),
        }
        let Some(from) = self.from else { return };
        let mut scratch = self.scratch;
        match self.get(from) {
            Some(c) => c.process(input, &mut [&mut scratch[..n]]),
            None => scratch[..n].copy_from_slice(input),
        }
        for i in 0..n {
            let t = (self.fade as f32 / self.fade_len.max(1) as f32).min(1.0);
            out[i] = scratch[i] + (out[i] - scratch[i]) * t;
            self.fade += 1;
        }
        if self.fade >= self.fade_len {
            self.from = None;
            if from == Slot::Retiring {
                self.retired = self.retiring.take();
            }
        }
    }
}

/// What the panel shows of the chain.
#[derive(Debug, Default, Clone, Copy)]
pub struct Readings {
    pub gate_open: bool,
    /// Compressor gain reduction in dB (0 or below).
    pub gain_reduction_db: f32,
}

/// An on/off switch that fades.
#[derive(Debug, Clone)]
struct Switch(Smoother);

impl Switch {
    fn new() -> Self {
        Self(Smoother::new(GLIDE_MS))
    }
    fn prepare(&mut self, sample_rate: f64, on: bool) {
        self.0.set_sample_rate(sample_rate);
        self.0.reset(if on { 1.0 } else { 0.0 });
    }
    fn set(&mut self, on: bool) {
        self.0.set_target(if on { 1.0 } else { 0.0 });
    }
    #[inline]
    fn next(&mut self) -> f32 {
        self.0.next_sample()
    }
}

pub struct Amp {
    sample_rate: f64,
    gate: Gate,
    comp: Compressor,
    crossover: Crossover,
    drive: Drive,
    low_delay: Delay,
    high_delay: Delay,
    dry_delay: Delay,
    eq: [EqBand; 6],
    eq_settings: [(f32, f32); 6],
    pub cabs: CabRack,

    input: Smoother,
    output: Smoother,
    drive_gain: Smoother,
    drive_level: Smoother,
    drive_blend: Smoother,
    comp_mix: Smoother,
    cab_blend: Smoother,
    gate_on: Switch,
    comp_on: Switch,
    drive_on: Switch,
    /// Fades between driving the highs (0) and the full range (1, DI).
    full_range: Switch,
    eq_on: Switch,
    cab_on: Switch,
    mute: Switch,

    pre: [f32; CHUNK],
    cab: [f32; CHUNK],
    pub readings: Readings,
}

impl Amp {
    /// Builds the chain for `sample_rate`, starting at `params`' values.
    /// Allocates; call from `prepare`.
    pub fn new(sample_rate: f64, params: &BassParams, user_ir: Option<Convolver>) -> Self {
        let drive = Drive::new(sample_rate);
        let latency = drive.latency();
        let mut amp = Self {
            sample_rate,
            gate: Gate::new(sample_rate),
            comp: Compressor::new(sample_rate, 1, 0.0),
            crossover: Crossover::default(),
            drive,
            low_delay: Delay::new(latency),
            high_delay: Delay::new(latency),
            dry_delay: Delay::new(latency),
            eq: std::array::from_fn(|_| EqBand::new()),
            eq_settings: [(f32::NAN, f32::NAN); 6],
            cabs: CabRack::new(sample_rate, user_ir),
            input: Smoother::new(GLIDE_MS),
            output: Smoother::new(GLIDE_MS),
            drive_gain: Smoother::new(GLIDE_MS),
            drive_level: Smoother::new(GLIDE_MS),
            drive_blend: Smoother::new(GLIDE_MS),
            comp_mix: Smoother::new(GLIDE_MS),
            cab_blend: Smoother::new(GLIDE_MS),
            gate_on: Switch::new(),
            comp_on: Switch::new(),
            drive_on: Switch::new(),
            full_range: Switch::new(),
            eq_on: Switch::new(),
            cab_on: Switch::new(),
            mute: Switch::new(),
            pre: [0.0; CHUNK],
            cab: [0.0; CHUNK],
            readings: Readings::default(),
        };
        let p = params;
        for (s, v) in [
            (&mut amp.input, db_to_gain(p.input.value())),
            (&mut amp.output, db_to_gain(p.output.value())),
            (&mut amp.drive_gain, db_to_gain(p.drive.value())),
            (&mut amp.drive_level, db_to_gain(p.drive_level.value())),
            (&mut amp.drive_blend, p.drive_blend.value()),
            (&mut amp.comp_mix, p.comp_mix.value()),
            (&mut amp.cab_blend, p.cab_blend.value()),
        ] {
            s.set_sample_rate(sample_rate);
            s.reset(v);
        }
        amp.gate_on.prepare(sample_rate, p.gate_on.value());
        amp.comp_on.prepare(sample_rate, p.comp_on.value());
        amp.drive_on.prepare(sample_rate, p.drive_on.value());
        amp.full_range
            .prepare(sample_rate, Drive::full_range(p.voicing.value()));
        amp.eq_on.prepare(sample_rate, p.eq_on.value());
        amp.cab_on.prepare(sample_rate, p.cab_on.value());
        amp.mute.prepare(sample_rate, p.mute.value());
        amp.apply(p);
        // start on the chosen cabinet, not fading to it
        let first = match p.cabinet.value() {
            Cabinet::User if amp.cabs.has_user() => Slot::User,
            Cabinet::User => Slot::BuiltIn(0),
            c => Slot::BuiltIn(c as usize),
        };
        amp.cabs.current = first;
        amp.cabs.from = None;
        amp
    }

    /// The chain's delay in samples.
    pub fn latency(&self) -> usize {
        self.drive.latency()
    }

    pub fn reset(&mut self) {
        self.gate.reset();
        self.comp.reset();
        self.crossover.reset();
        self.drive.reset();
        self.low_delay.reset();
        self.high_delay.reset();
        self.dry_delay.reset();
        self.eq.iter_mut().for_each(EqBand::reset);
        self.cabs.reset();
    }

    /// Reads the parameters: once per block.
    fn apply(&mut self, p: &BassParams) {
        let sr = self.sample_rate;
        self.input.set_target(db_to_gain(p.input.value()));
        self.output.set_target(db_to_gain(p.output.value()));

        self.gate.set_threshold_db(p.gate_threshold.value());
        // the knob is the time to fall 60 dB, the gate's the time to fall 63%
        self.gate.set_release_ms(p.gate_release.value() / 6.9);
        self.gate_on.set(p.gate_on.value());

        self.comp.set_threshold_db(p.comp_threshold.value());
        self.comp.set_ratio(p.comp_ratio.value());
        self.comp.set_attack_ms(p.comp_attack.value());
        self.comp.set_release_ms(p.comp_release.value());
        self.comp.set_makeup_db(p.comp_makeup.value());
        self.comp_mix.set_target(p.comp_mix.value());
        self.comp_on.set(p.comp_on.value());

        self.crossover.set(p.crossover.value(), sr);
        self.drive.set_voicing(p.voicing.value());
        self.drive.set_tone(p.drive_tone.value());
        self.drive.set_presence(p.presence.value());
        self.full_range.set(Drive::full_range(p.voicing.value()));
        self.drive_gain.set_target(db_to_gain(p.drive.value()));
        self.drive_level
            .set_target(db_to_gain(p.drive_level.value()));
        self.drive_blend.set_target(p.drive_blend.value());
        self.drive_on.set(p.drive_on.value());

        let eq = [
            (EqShape::HighPass, p.high_pass.value(), 0.707, 0.0),
            (EqShape::LowShelf, 80.0, 0.707, p.bass.value()),
            (
                EqShape::Bell,
                p.low_mid_freq.value(),
                0.9,
                p.low_mid.value(),
            ),
            (
                EqShape::Bell,
                p.high_mid_freq.value(),
                0.9,
                p.high_mid.value(),
            ),
            (EqShape::HighShelf, 4_000.0, 0.707, p.treble.value()),
            (EqShape::LowPass, p.low_pass.value(), 0.707, 0.0),
        ];
        for ((band, setting), (shape, hz, q, db)) in
            self.eq.iter_mut().zip(&mut self.eq_settings).zip(eq)
        {
            if *setting != (hz, db) {
                *setting = (hz, db);
                band.set(shape, hz, q, db, sr);
            }
        }
        self.eq_on.set(p.eq_on.value());

        self.cabs.select(p.cabinet.value());
        self.cab_blend.set_target(p.cab_blend.value());
        self.cab_on.set(p.cab_on.value());
        self.mute.set(p.mute.value());
    }

    /// Runs `samples` through the chain in place. `tuner` receives the
    /// signal after the input gain, before anything else touches it.
    pub fn process(&mut self, p: &BassParams, samples: &mut [f32], mut tuner: impl FnMut(&[f32])) {
        self.apply(p);
        for chunk in samples.chunks_mut(CHUNK) {
            self.process_chunk(chunk, &mut tuner);
        }
        self.readings.gate_open = self.gate.is_open();
        self.readings.gain_reduction_db = self.comp.gain_reduction_db();
    }

    fn process_chunk(&mut self, x: &mut [f32], tuner: &mut impl FnMut(&[f32])) {
        let n = x.len();
        for s in x.iter_mut() {
            *s *= self.input.next_sample();
        }
        tuner(x);

        for (i, &input) in x.iter().enumerate() {
            // gate
            let gated = self.gate.process(input);
            let mut s = input + (gated - input) * self.gate_on.next();

            // compressor (runs either way, so it's settled when switched in)
            let mut frame = [s];
            self.comp.process_frame(&mut frame);
            let comped = s + (frame[0] - s) * self.comp_mix.next_sample();
            s += (comped - s) * self.comp_on.next();

            // drive: lows clean, highs through the clipper (or, for DI, the
            // whole signal through it)
            let (low, high) = self.crossover.split(s);
            let full = self.full_range.next();
            let (low, high) = (low * (1.0 - full), high + (s - high) * full);
            let driven = self.drive.process(high, self.drive_gain.next_sample())
                * self.drive_level.next_sample();
            let (low, high) = (self.low_delay.process(low), self.high_delay.process(high));
            let blend = self.drive_blend.next_sample();
            let wet = low + high + (driven - high) * blend;
            let dry = self.dry_delay.process(s);
            s = dry + (wet - dry) * self.drive_on.next();

            // EQ
            let eqd = self.eq.iter_mut().fold(s, |v, b| b.process(v));
            s += (eqd - s) * self.eq_on.next();

            self.pre[i] = s;
        }

        // cabinet
        let (pre, cab) = (&self.pre[..n], &mut self.cab[..n]);
        self.cabs.process(pre, cab);
        for (i, out) in x.iter_mut().enumerate() {
            let direct = self.pre[i];
            let amount = self.cab_blend.next_sample() * self.cab_on.next();
            let mixed = direct + (self.cab[i] - direct) * amount;
            let gain = self.output.next_sample() * (1.0 - self.mute.next());
            *out = mixed * gain;
        }
    }
}

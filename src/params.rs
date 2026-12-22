//! Every control on the amp, in signal order: input, gate, compressor,
//! drive, EQ, cabinet, output.

use ichos::prelude::*;

/// The drive stage's character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voicing {
    /// A warm valve preamp: asymmetric, even harmonics, rounded peaks.
    Tube,
    /// Gritty overdrive with a push in the upper mids, for rock.
    Grit,
    /// Square-edged fuzz: hard clipping driven hard.
    Fuzz,
    /// A tube-style preamp in a DI box: drives the full range (the
    /// crossover is bypassed), mids scooped going in, a speaker-sim filter
    /// coming out, so it sounds finished with the cabinet off.
    Di,
}

impl ParamEnum for Voicing {
    const NAMES: &'static [&'static str] = &["Tube", "Grit", "Fuzz", "DI"];
    fn from_index(index: usize) -> Self {
        [Self::Tube, Self::Grit, Self::Fuzz, Self::Di][index.min(3)]
    }
    fn index(self) -> usize {
        self as usize
    }
}

/// The speaker cabinet the amp plays through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cabinet {
    /// Four 10" speakers: punchy, with a bright cone edge.
    FourTen,
    /// Eight 10" speakers: big low mids, a fat wall of sound.
    EightTen,
    /// One 15" speaker: deep, round and dark.
    OneFifteen,
    /// Two 12" speakers: tight, mid-forward, between the others.
    TwoTwelve,
    /// An impulse response loaded from a file.
    User,
}

impl Cabinet {
    pub const BUILT_IN: [Cabinet; 4] = [
        Self::FourTen,
        Self::EightTen,
        Self::OneFifteen,
        Self::TwoTwelve,
    ];
}

impl ParamEnum for Cabinet {
    const NAMES: &'static [&'static str] = &["4x10", "8x10", "1x15", "2x12", "User IR"];
    fn from_index(index: usize) -> Self {
        [
            Self::FourTen,
            Self::EightTen,
            Self::OneFifteen,
            Self::TwoTwelve,
            Self::User,
        ][index.min(4)]
    }
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Params)]
pub struct BassParams {
    // input
    pub input: FloatParam,
    // noise gate
    pub gate_on: BoolParam,
    pub gate_threshold: FloatParam,
    pub gate_release: FloatParam,
    // compressor
    pub comp_on: BoolParam,
    pub comp_threshold: FloatParam,
    pub comp_ratio: FloatParam,
    pub comp_attack: FloatParam,
    pub comp_release: FloatParam,
    pub comp_makeup: FloatParam,
    pub comp_mix: FloatParam,
    // drive (highs above the crossover; the full range for DI)
    pub drive_on: BoolParam,
    pub voicing: EnumParam<Voicing>,
    pub drive: FloatParam,
    pub crossover: FloatParam,
    pub drive_tone: FloatParam,
    pub drive_level: FloatParam,
    pub drive_blend: FloatParam,
    /// An upper-mid/treble shelf on the driven signal only.
    pub presence: FloatParam,
    // EQ
    pub eq_on: BoolParam,
    pub bass: FloatParam,
    pub low_mid: FloatParam,
    pub low_mid_freq: FloatParam,
    pub high_mid: FloatParam,
    pub high_mid_freq: FloatParam,
    pub treble: FloatParam,
    pub high_pass: FloatParam,
    pub low_pass: FloatParam,
    // cabinet
    pub cab_on: BoolParam,
    pub cabinet: EnumParam<Cabinet>,
    pub cab_blend: FloatParam,
    // output
    pub output: FloatParam,
    pub mute: BoolParam,
}

fn db(id: &'static str, name: &'static str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(id, name, default, FloatRange::Linear { min, max })
        .with_unit(" dB")
        .with_decimals(1)
}

fn hz(id: &'static str, name: &'static str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(
        id,
        name,
        default,
        FloatRange::Skewed {
            min,
            max,
            factor: 0.3,
        },
    )
    .with_unit(" Hz")
    .with_decimals(0)
}

fn ms(id: &'static str, name: &'static str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(
        id,
        name,
        default,
        FloatRange::Skewed {
            min,
            max,
            factor: 0.35,
        },
    )
    .with_unit(" ms")
    .with_decimals(1)
}

fn amount(id: &'static str, name: &'static str, default: f32) -> FloatParam {
    FloatParam::new(id, name, default, FloatRange::Linear { min: 0.0, max: 1.0 }).with_decimals(2)
}

impl Default for BassParams {
    fn default() -> Self {
        Self {
            input: db("input", "Input", 0.0, -12.0, 24.0),

            gate_on: BoolParam::new("gate_on", "Gate", true),
            gate_threshold: db("gate_threshold", "Gate Threshold", -65.0, -90.0, -20.0),
            gate_release: ms("gate_release", "Gate Release", 80.0, 5.0, 500.0),

            comp_on: BoolParam::new("comp_on", "Compressor", true),
            comp_threshold: db("comp_threshold", "Comp Threshold", -20.0, -50.0, 0.0),
            comp_ratio: FloatParam::new(
                "comp_ratio",
                "Comp Ratio",
                4.0,
                FloatRange::Skewed {
                    min: 1.0,
                    max: 20.0,
                    factor: 0.4,
                },
            )
            .with_unit(":1")
            .with_decimals(1),
            comp_attack: ms("comp_attack", "Comp Attack", 10.0, 0.1, 100.0),
            comp_release: ms("comp_release", "Comp Release", 120.0, 10.0, 1000.0),
            comp_makeup: db("comp_makeup", "Comp Makeup", 4.0, 0.0, 24.0),
            comp_mix: amount("comp_mix", "Comp Mix", 1.0),

            drive_on: BoolParam::new("drive_on", "Drive", false),
            voicing: EnumParam::new("voicing", "Voicing", Voicing::Tube),
            drive: db("drive", "Drive", 12.0, 0.0, 40.0),
            crossover: hz("crossover", "Crossover", 150.0, 50.0, 500.0),
            drive_tone: hz("drive_tone", "Drive Tone", 4_000.0, 800.0, 12_000.0),
            drive_level: db("drive_level", "Drive Level", -6.0, -30.0, 12.0),
            drive_blend: amount("drive_blend", "Drive Blend", 1.0),
            presence: db("presence", "Presence", 0.0, -12.0, 12.0),

            eq_on: BoolParam::new("eq_on", "EQ", true),
            bass: db("bass", "Bass", 0.0, -15.0, 15.0),
            low_mid: db("low_mid", "Low Mid", 0.0, -15.0, 15.0),
            low_mid_freq: hz("low_mid_freq", "Low Mid Freq", 250.0, 100.0, 1_000.0),
            high_mid: db("high_mid", "High Mid", 0.0, -15.0, 15.0),
            high_mid_freq: hz("high_mid_freq", "High Mid Freq", 1_500.0, 500.0, 5_000.0),
            treble: db("treble", "Treble", 0.0, -15.0, 15.0),
            high_pass: hz("high_pass", "High Pass", 30.0, 20.0, 200.0),
            low_pass: hz("low_pass", "Low Pass", 16_000.0, 2_000.0, 20_000.0),

            cab_on: BoolParam::new("cab_on", "Cabinet", true),
            cabinet: EnumParam::new("cabinet", "Cabinet Type", Cabinet::FourTen),
            cab_blend: amount("cab_blend", "DI / Cab", 0.7),

            output: db("output", "Output", 0.0, -36.0, 12.0),
            mute: BoolParam::new("mute", "Mute (Tune)", false),
        }
    }
}

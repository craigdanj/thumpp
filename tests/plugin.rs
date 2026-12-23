//! Renders Thumpp offline and checks what comes out.

use ichos::prelude::*;
use ichos::{OfflineRender, Rendered, render_offline};
use thumpp::Thumpp;

const SR: f32 = 48_000.0;

/// A mono bass-like note at `hz`: a few harmonics, one second long.
fn note(hz: f32, level: f32) -> Vec<Vec<f32>> {
    let wave = (0..SR as usize)
        .map(|i| {
            let t = std::f32::consts::TAU * hz * i as f32 / SR;
            level * (t.sin() + 0.5 * (2.0 * t).sin() + 0.25 * (3.0 * t).sin()) / 1.75
        })
        .collect();
    vec![wave]
}

/// Runs `input` through Thumpp with `set` applied to its parameters.
fn run(input: &[Vec<f32>], set: &[(&str, f32)]) -> Rendered {
    let mut plugin = Thumpp::default();
    let params = plugin.params();
    for (id, value) in set {
        let param = params
            .list()
            .into_iter()
            .find(|p| p.id() == *id)
            .unwrap_or_else(|| panic!("no parameter {id}"));
        param.set_normalized(param.normalized_of(*value));
    }
    let before = ichos::audio_thread::violations();
    let out = render_offline(
        &mut plugin,
        &OfflineRender {
            frames: input[0].len(),
            input,
            ..OfflineRender::default()
        },
    );
    // debug builds count allocations made in `process`: there must be none
    assert_eq!(
        ichos::audio_thread::violations(),
        before,
        "process allocated"
    );
    out
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Every section off: what's left is a delay and unity gain.
const BYPASS: &[(&str, f32)] = &[
    ("gate_on", 0.0),
    ("comp_on", 0.0),
    ("drive_on", 0.0),
    ("eq_on", 0.0),
    ("cab_on", 0.0),
];

#[test]
fn parameters_are_valid() {
    ichos::params::validate(&*Thumpp::default().params()).unwrap();
}

#[test]
fn with_everything_off_the_output_is_the_input_delayed_on_both_sides() {
    let input = note(55.0, 0.5);
    let out = run(&input, BYPASS);
    assert_eq!(out.audio.len(), 2, "stereo out");
    let latency = out.latency as usize;
    assert!(latency > 0, "the drive's oversampling adds latency");
    let worst = (4_800..48_000)
        .map(|i| (out.audio[0][i] - input[0][i - latency]).abs())
        .fold(0.0, f32::max);
    assert!(worst < 1e-4, "off by {worst}");
    assert_eq!(out.audio[0], out.audio[1]);
}

#[test]
fn the_default_sound_is_healthy() {
    let out = run(&note(41.2, 0.4), &[]);
    let tail = &out.audio[0][9_600..];
    assert!(tail.iter().all(|s| s.is_finite()));
    let level = rms(tail);
    assert!(level > 0.05 && level < 1.0, "rms {level}");
}

#[test]
fn drive_leaves_the_lows_alone() {
    // a pure 40 Hz tone sits under the crossover: driven hard, it barely changes
    let wave: Vec<f32> = (0..SR as usize)
        .map(|i| 0.5 * (std::f32::consts::TAU * 40.0 * i as f32 / SR).sin())
        .collect();
    let input = vec![wave];
    let mut set = BYPASS.to_vec();
    let clean = run(&input, &set);
    set.extend([
        ("drive_on", 1.0),
        ("drive", 40.0),
        ("voicing", 2.0),
        ("crossover", 300.0),
    ]);
    let driven = run(&input, &set);
    let (a, b) = (
        rms(&clean.audio[0][9_600..]),
        rms(&driven.audio[0][9_600..]),
    );
    let db = 20.0 * (b / a).log10();
    assert!(db.abs() < 1.5, "the lows changed by {db} dB");
}

#[test]
fn drive_adds_harmonics_up_top() {
    let wave: Vec<f32> = (0..SR as usize)
        .map(|i| 0.5 * (std::f32::consts::TAU * 800.0 * i as f32 / SR).sin())
        .collect();
    let input = vec![wave];
    let mut set = BYPASS.to_vec();
    set.extend([
        ("drive_on", 1.0),
        ("drive", 30.0),
        ("voicing", 2.0),
        ("drive_level", 0.0),
        ("drive_tone", 12_000.0),
    ]);
    let out = run(&input, &set).audio;
    let tail = &out[0][9_600..];
    assert!(tail.iter().all(|s| s.is_finite() && s.abs() < 4.0));
    // hard-clipped, the 800 Hz sine is nearly square: its RMS nears its peak
    let peak = tail.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(rms(tail) > peak * 0.75, "rms {} peak {peak}", rms(tail));
}

/// The level of `hz` in `samples` (Goertzel), as an amplitude.
fn level_at(samples: &[f32], hz: f32) -> f32 {
    let w = std::f32::consts::TAU * hz / SR;
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, &s) in samples.iter().enumerate() {
        let t = w * i as f32;
        re += f64::from(s * t.cos());
        im += f64::from(s * t.sin());
    }
    (2.0 * (re * re + im * im).sqrt() / samples.len() as f64) as f32
}

/// Harmonics 2–5 against the fundamental, in dB.
fn harmonics_db(samples: &[f32], hz: f32) -> f32 {
    let fundamental = level_at(samples, hz);
    let harmonics = (2..=5)
        .map(|k| level_at(samples, hz * k as f32).powi(2))
        .sum::<f32>()
        .sqrt();
    20.0 * (harmonics / fundamental).log10()
}

#[test]
fn di_drives_the_lows_too() {
    // the 40 Hz tone the other voicings leave clean, DI distorts
    let wave: Vec<f32> = (0..SR as usize)
        .map(|i| 0.5 * (std::f32::consts::TAU * 40.0 * i as f32 / SR).sin())
        .collect();
    let input = vec![wave];
    let mut set = BYPASS.to_vec();
    set.extend([
        ("drive_on", 1.0),
        ("drive", 30.0),
        ("crossover", 300.0),
        ("drive_tone", 12_000.0),
    ]);
    let tube = run(&input, &[set.as_slice(), &[("voicing", 0.0)]].concat()).audio;
    let di = run(&input, &[set.as_slice(), &[("voicing", 3.0)]].concat()).audio;
    assert!(di[0].iter().all(|s| s.is_finite() && s.abs() < 4.0));
    // a whole number of 40 Hz cycles after the drive has settled
    let window = |out: &[Vec<f32>]| out[0][9_600..9_600 + 36_000].to_vec();
    let (tube, di) = (
        harmonics_db(&window(&tube), 40.0),
        harmonics_db(&window(&di), 40.0),
    );
    assert!(tube < -40.0, "Tube left harmonics at {tube} dB");
    assert!(di > -25.0, "DI only reached {di} dB of harmonics");
}

#[test]
fn presence_lifts_the_driven_top() {
    let wave: Vec<f32> = (0..SR as usize)
        .map(|i| 0.02 * (std::f32::consts::TAU * 6_000.0 * i as f32 / SR).sin())
        .collect();
    let input = vec![wave];
    let mut set = BYPASS.to_vec();
    set.extend([
        ("drive_on", 1.0),
        ("drive", 0.0),
        ("drive_level", 0.0),
        ("drive_tone", 12_000.0),
        ("drive_blend", 1.0),
    ]);
    let flat = run(&input, &[set.as_slice(), &[("presence", 0.0)]].concat()).audio;
    let lifted = run(&input, &[set.as_slice(), &[("presence", 12.0)]].concat()).audio;
    let db = 20.0 * (rms(&lifted[0][9_600..]) / rms(&flat[0][9_600..])).log10();
    assert!(db > 8.0, "presence lifted 6 kHz by only {db} dB");
}

#[test]
fn the_gate_silences_hiss_between_notes() {
    let hiss: Vec<f32> = (0..SR as usize)
        .map(|i| 0.000_2 * if i % 3 == 0 { 1.0 } else { -0.5 })
        .collect();
    let mut set = BYPASS.to_vec();
    set.extend([("gate_on", 1.0), ("gate_threshold", -50.0)]);
    let out = run(&[hiss], &set).audio;
    assert!(rms(&out[0][9_600..]) < 1e-6);
}

#[test]
fn the_compressor_evens_out_loud_and_soft_notes() {
    let mut set = BYPASS.to_vec();
    set.extend([
        ("comp_on", 1.0),
        ("comp_threshold", -30.0),
        ("comp_ratio", 10.0),
        ("comp_makeup", 0.0),
    ]);
    let loud = rms(&run(&note(55.0, 0.8), &set).audio[0][9_600..]);
    let soft = rms(&run(&note(55.0, 0.1), &set).audio[0][9_600..]);
    // 18 dB apart going in; much closer coming out
    let db = 20.0 * (loud / soft).log10();
    assert!(db < 8.0, "{db} dB apart");
}

#[test]
fn mute_silences_the_output() {
    let out = run(&note(55.0, 0.5), &[("mute", 1.0)]).audio;
    assert!(out[0][9_600..].iter().all(|s| s.abs() < 1e-6));
}

#[test]
fn every_cabinet_and_voicing_stays_finite_and_bounded() {
    for cab in 0..4 {
        for voicing in 0..4 {
            let out = run(
                &note(41.2, 0.9),
                &[
                    ("cabinet", cab as f32),
                    ("voicing", voicing as f32),
                    ("drive_on", 1.0),
                    ("drive", 40.0),
                    ("input", 12.0),
                ],
            )
            .audio;
            assert!(
                out[0].iter().all(|s| s.is_finite() && s.abs() < 8.0),
                "cab {cab}, voicing {voicing}"
            );
        }
    }
}

#[test]
fn factory_presets_load() {
    let presets = Thumpp::factory_presets();
    assert_eq!(presets.len(), 8);
    let plugin = Thumpp::default();
    for preset in &presets {
        preset.values(&*plugin.params()).unwrap();
    }
}

/// Loads an impulse response file as a user would and plays through it.
#[test]
fn a_user_ir_is_loaded_and_played() {
    use ichos::io::{AudioData, FileFormat, SampleFormat, write_file};

    // two echoes and nothing else: unlike any cabinet
    let mut ir = vec![0.0f32; 4_800];
    (ir[0], ir[2_400]) = (0.5, 0.25);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join("two-echoes.wav");
    let audio = AudioData {
        sample_rate: 48_000,
        channels: vec![ir],
    };
    write_file(&path, &audio, FileFormat::Wav(SampleFormat::Float32)).unwrap();

    // a click every quarter second for eight seconds
    let mut input = vec![0.0f32; 8 * 48_000];
    input.iter_mut().step_by(12_000).for_each(|x| *x = 0.5);
    let input = [input];
    // the file loads on its own thread, so it may miss a render as fast as this
    let mut echo = 0.0;
    for _ in 0..10 {
        let mut plugin = Thumpp::default();
        let params = plugin.params();
        let user_cab = [("cab_on", 1.0), ("cabinet", 4.0), ("cab_blend", 1.0)];
        for (id, value) in BYPASS.iter().chain(&user_cab) {
            let param = params.list().into_iter().find(|p| p.id() == *id).unwrap();
            param.set_normalized(param.normalized_of(*value));
        }
        plugin.shared().request(Some(path.clone()));
        let out = render_offline(
            &mut plugin,
            &OfflineRender {
                frames: input[0].len(),
                input: &input,
                ..OfflineRender::default()
            },
        );
        let last = 31 * 12_000 + out.latency as usize;
        let peak = |at: usize| out.audio[0][at - 8..at + 8].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        echo = peak(last + 2_400) / peak(last);
        if echo > 0.1 {
            break;
        }
    }
    assert!((echo - 0.5).abs() < 0.02, "the second echo is {echo} of the first");
}

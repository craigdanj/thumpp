//! The front panel on Ichos's Vello widgets: the chroma-metallic skin on a navy
//! chassis, each section glowing in its own colour.
//!
//! Knobs, switches and choices bind straight to the parameters, so drags
//! reach the host as automation gestures and right-click offers MIDI learn.
//! The preset bar, undo and the IR picker are egui, drawn over the panel.
//! Where the GPU can't be used, the crug panel in [`super`] opens instead.

use super::Panel;
use crate::Shared;
use crate::dsp::drive::Drive;
use crate::params::{BassParams, Cabinet};
use crate::status::Status;
use crate::tuner;
use ichos::PresetLibrary;
use ichos::dsp::PitchDetector;
use ichos::dsp::monitor::TapReader;
use ichos::gui::{FileDialog, PresetBar, file_slot, undo_buttons};
use ichos::prelude::*;
use ichos::vello::paint::{alpha, mix};
use ichos::vello::skin::{
    ButtonLook, ButtonShape, ChromaMetallicSkin, DisplayLook, Interaction, LedLook,
};
use ichos::vello::{
    Align2, Chassis, Color32, Knob, Meter, Module, Palette, Pos2, Rect, Segmented, Stroke, Switch,
    Theme, Ui, Vec2, VelloEditor, caption, layout,
};
use std::f32::consts::FRAC_PI_2;
use std::sync::Mutex;
use std::time::Instant;

pub const SIZE: (u32, u32) = (1180, 660);
/// The smallest the panel scales to, as a fraction of [`SIZE`].
const MIN_SCALE: f32 = 0.75;

const INPUT: Color32 = Color32::from_rgb(53, 224, 138);
const COMP: Color32 = Color32::from_rgb(40, 170, 255);
const DRIVE: Color32 = Color32::from_rgb(255, 112, 48);
const EQ: Color32 = Color32::from_rgb(226, 158, 40);
const CAB: Color32 = Color32::from_rgb(170, 90, 255);
const OUTPUT: Color32 = Color32::from_rgb(255, 138, 31);
const MUTE: Color32 = Color32::from_rgb(255, 60, 60);
const LCD: Color32 = Color32::from_rgb(60, 255, 120);
const TITLE: Color32 = Color32::from_rgb(255, 150, 40);
/// The EQ's bands: bass, low mid, high mid, treble.
const BANDS: [Color32; 4] = [
    Color32::from_rgb(255, 70, 60),
    Color32::from_rgb(255, 190, 40),
    Color32::from_rgb(40, 220, 200),
    Color32::from_rgb(230, 80, 230),
];

/// Lowest level the meters show, in dB.
const FLOOR_DB: f32 = -60.0;
/// How long the tuner keeps showing a note after the signal fades, in s.
const TUNER_HOLD_S: f32 = 0.4;
/// The compressor's soft knee, in dB (as the DSP uses).
const KNEE_DB: f32 = 6.0;

/// The chroma-metallic skin, without corner brackets, on a navy chassis.
pub fn theme() -> Theme {
    let base = Palette::chroma_metallic();
    let navy = Palette {
        background: Color32::from_rgb(8, 13, 20),
        chassis: Color32::from_rgb(18, 28, 42),
        chassis_rim: Color32::from_rgb(40, 56, 78),
        module: Color32::from_rgb(24, 34, 48),
        well: Color32::from_rgb(8, 12, 19),
        screen: Color32::from_rgb(5, 9, 11),
        ..base
    };
    Theme::chroma_metallic()
        .with_palette(navy)
        .with_skin(ChromaMetallicSkin {
            brackets: false,
            ..ChromaMetallicSkin::default()
        })
}

fn to_db(x: f32) -> f32 {
    20.0 * x.max(1e-6).log10()
}

/// Everything the panel keeps between frames.
pub struct View {
    params: Arc<BassParams>,
    status: Arc<Status>,
    shared: Arc<Shared>,
    tap: Arc<Mutex<TapReader>>,
    presets: PresetBar,
    dialog: FileDialog,
    /// Made once the sample rate is known.
    pitch: Option<PitchDetector>,
    /// The last pitch found, and how long ago, in s.
    note: Option<(f32, f32)>,
    /// Meter levels in dB, falling smoothly.
    meters: (f32, f32),
    last_frame: Instant,
}

impl View {
    pub fn new(
        params: Arc<BassParams>,
        status: Arc<Status>,
        shared: Arc<Shared>,
        tap: Arc<Mutex<TapReader>>,
        library: PresetLibrary,
    ) -> Self {
        Self {
            params,
            status,
            shared,
            tap,
            presets: PresetBar::new(library),
            dialog: FileDialog::new("Load cabinet impulse response")
                .filter("Audio", &["wav", "flac", "aif", "aiff"]),
            pitch: None,
            note: None,
            meters: (FLOOR_DB, FLOOR_DB),
            last_frame: Instant::now(),
        }
    }

    fn update(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;

        let (input, output) = self.status.take_levels();
        let fall = 30.0 * dt; // 30 dB/s
        let follow = |shown: f32, peak: f32| to_db(peak).max(shown - fall).max(FLOOR_DB);
        self.meters = (follow(self.meters.0, input), follow(self.meters.1, output));

        let sr = self.status.sample_rate();
        if sr > 0.0
            && self
                .pitch
                .as_ref()
                .is_none_or(|p| p.sample_rate() != f64::from(sr))
        {
            self.pitch = Some(tuner::detector(sr));
        }
        if let Ok(mut tap) = self.tap.try_lock() {
            let pitch = &mut self.pitch;
            tap.drain(|frame| {
                if let Some(pitch) = pitch {
                    pitch.push(frame[0]);
                }
            });
        }
        if let Some((_, age)) = &mut self.note {
            *age += dt;
        }
        if let Some(hz) = self.pitch.as_mut().and_then(PitchDetector::detect) {
            // glide a little so the needle doesn't jitter
            let hz = match self.note {
                Some((old, _)) if (hz / old - 1.0).abs() < 0.03 => old + (hz - old) * 0.35,
                _ => hz,
            };
            self.note = Some((hz, 0.0));
        }
        if self.note.is_some_and(|(_, age)| age > TUNER_HOLD_S) {
            self.note = None;
        }
    }
}

/// The editor, falling back to the crug `panel` without a GPU.
pub fn editor(view: View, panel: Panel) -> Box<dyn Editor> {
    VelloEditor::new(SIZE, view, draw)
        // resizable, the whole panel scaling to fit, down to 75%
        .with_scaling(MIN_SCALE)
        .with_theme(theme())
        .with_fallback(super::editor(panel))
        .boxed()
}

pub(crate) fn draw(ui: &mut Ui<'_>, v: &mut View) {
    v.update();
    let p = v.params.clone();

    let inside = Chassis::new().margin(16.0).show(ui, ui.rect());
    let (bar, rest) = layout::split_top(inside, 70.0, 12.0);
    header(ui, v, &p, bar);
    let rows = layout::rows_weighted(rest, &[1.0, 1.1], 14.0);
    let top = layout::columns_weighted(rows[0], &[505.0, 810.0, 575.0], 14.0);
    input(ui, v, &p, top[0]);
    compressor(ui, v, &p, top[1]);
    drive(ui, &p, top[2]);
    let bottom = layout::columns_weighted(rows[1], &[845.0, 740.0, 300.0], 14.0);
    eq(ui, &p, bottom[0]);
    cabinet(ui, v, &p, bottom[1]);
    output(ui, v, &p, bottom[2]);
}

// ---- small parts ---------------------------------------------------------------

/// Sets a parameter as one gesture, as a click does.
fn set(ui: &Ui<'_>, param: &dyn Param, normalized: f32) {
    let host = ui.host();
    host.begin_edit(param);
    host.set_param(param, normalized);
    host.end_edit(param);
}

/// A knob with a glowing arc and − / + at its ends.
fn knob<'a>(param: &'a FloatParam, label: &str, accent: Color32) -> Knob<'a> {
    Knob::new(param)
        .label(label)
        .accent(accent)
        .arc(true)
        .range_labels("−", "+")
}

/// An ON switch at the right of a module's header.
fn header_switch(ui: &mut Ui<'_>, param: &BoolParam, accent: Color32, header: Rect) {
    let at = Pos2::new(header.right() - 104.0, header.center().y - 6.0);
    Switch::new(param)
        .label("ON")
        .accent(accent)
        .tooltip("Turns this module on or off")
        .show(ui, at);
}

/// A status lamp.
fn lamp(ui: &mut Ui<'_>, center: Pos2, on: bool, color: Color32) {
    let theme = ui.theme().clone();
    theme.skin.led(
        &mut ui.painter(),
        &LedLook {
            center,
            radius: 5.0,
            color,
            level: if on { 1.0 } else { 0.0 },
        },
        &theme.palette,
    );
}

/// An LED-ladder dB meter, `width` wide, centred in `rect`.
fn meter(ui: &mut Ui<'_>, db: f32, rect: Rect, width: f32) {
    let bar = Rect::from_center_size(rect.center(), Vec2::new(width, rect.height()));
    Meter::db(db, FLOOR_DB).segments(40).show(ui, bar);
}

// ---- the header ----------------------------------------------------------------

fn header(ui: &mut Ui<'_>, v: &mut View, p: &Arc<BassParams>, bar: Rect) {
    let theme = ui.theme().clone();
    let title = theme.typography.heading(2.1).weight(850.0);
    let at = Pos2::new(bar.left() + 6.0, bar.top() + 26.0);
    {
        let mut painter = ui.painter();
        painter.soft_rect(
            Rect::from_min_size(at - Vec2::new(0.0, 16.0), Vec2::new(200.0, 32.0)),
            12.0,
            alpha(TITLE, 0.1),
            14.0,
        );
    }
    ui.text(
        at + Vec2::new(0.0, 2.0),
        Align2::LEFT_CENTER,
        "THUMPP",
        &title.color(Color32::from_black_alpha(200)),
    );
    let name = ui.text(at, Align2::LEFT_CENTER, "THUMPP", &title.color(TITLE));
    ui.text(
        Pos2::new(name.left() + 1.0, name.bottom() + 10.0),
        Align2::LEFT_CENTER,
        "BASS AMPLIFIER",
        &theme.typography.label().color(theme.palette.text_dim),
    );

    // From the right: mute over undo, then the tuner, then the presets.
    let (rest, buttons) = layout::split_right(bar, 160.0, 18.0);
    let (rest, lcd) = layout::split_right(rest, 380.0, 24.0);
    tuner(
        ui,
        v.note.map(|(hz, _)| hz),
        v.meters.0,
        Rect::from_center_size(lcd.center(), Vec2::new(380.0, 66.0)),
    );
    let mute = Rect::from_min_size(
        Pos2::new(buttons.center().x - 50.0, buttons.top() + 2.0),
        Vec2::new(100.0, 30.0),
    );
    mute_button(ui, &p.mute, mute);
    let undo = Rect::from_min_max(
        Pos2::new(buttons.left() + 4.0, mute.bottom() + 8.0),
        Pos2::new(buttons.right(), mute.bottom() + 32.0),
    );
    ui.egui_in("undo", undo, |ui| {
        ui.horizontal(|ui| undo_buttons(ui, &**p));
    });

    let presets = Rect::from_min_max(
        Pos2::new(name.right() + 40.0, bar.top() + 14.0),
        Pos2::new(rest.right(), bar.top() + 40.0),
    );
    let bar_presets = &mut v.presets;
    ui.egui_in("presets", presets, |ui| bar_presets.show(ui, &**p, None));
}

/// MUTE: a red-rimmed pill with a lamp, lit while muted.
fn mute_button(ui: &mut Ui<'_>, param: &BoolParam, rect: Rect) {
    if ui.pressed_in(rect) {
        set(ui, param, if param.value() { 0.0 } else { 1.0 });
    }
    let theme = ui.theme().clone();
    let on = param.value();
    let look = ButtonLook {
        rect,
        shape: ButtonShape::Pill,
        on: true,
        accent: if on {
            MUTE
        } else {
            mix(MUTE, Color32::BLACK, 0.4)
        },
        state: Interaction {
            hovered: ui.hovers(rect),
            ..Interaction::idle()
        },
    };
    theme.skin.button(&mut ui.painter(), &look, &theme.palette);
    let dot = rect.left_center() + Vec2::new(18.0, 0.0);
    theme.skin.led(
        &mut ui.painter(),
        &LedLook {
            center: dot,
            radius: 5.0,
            color: MUTE,
            level: if on { 1.0 } else { 0.35 },
        },
        &theme.palette,
    );
    ui.text(
        dot + Vec2::new(14.0, 0.0),
        Align2::LEFT_CENTER,
        "MUTE",
        &theme
            .typography
            .label()
            .size(13.0)
            .color(theme.palette.text),
    );
}

/// The tuner's LCD: an input lamp column, the note, and a curved cents
/// meter with a needle.
fn tuner(ui: &mut Ui<'_>, pitch: Option<f32>, input_db: f32, rect: Rect) {
    let theme = ui.theme().clone();
    theme.skin.display(
        &mut ui.painter(),
        &DisplayLook {
            rect,
            radius: 10.0,
            tint: LCD,
            lit: pitch.is_some(),
            state: Interaction::idle(),
        },
        &theme.palette,
    );
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let reading = pitch.map(|hz| {
        let midi = 69.0 + 12.0 * (hz / 440.0).log2();
        let note = midi.round();
        let name = NAMES[(note as i32).rem_euclid(12) as usize];
        let octave = (note as i32).div_euclid(12) - 1;
        (name, octave, (midi - note) * 100.0)
    });
    let inner = rect.shrink2(Vec2::new(12.0, 8.0));
    let (level, rest) = layout::split_left(inner, 6.0, 12.0);
    let (note_area, scale) = layout::split_left(rest, 72.0, 10.0);

    // the input lamps
    let level = Rect::from_center_size(level.center(), Vec2::new(5.0, inner.height() - 8.0));
    Meter::db(input_db, FLOOR_DB).segments(8).show(ui, level);

    // the note, with its octave as a subscript
    let big = theme.typography.heading(1.9).weight(760.0);
    let small = theme.typography.scale().size(10.0);
    match reading {
        Some((name, octave, _)) => {
            let r = ui.text(
                note_area.center() - Vec2::new(8.0, 0.0),
                Align2::CENTER_CENTER,
                name,
                &big.color(LCD),
            );
            ui.text(
                Pos2::new(r.right() + 2.0, r.bottom() - 7.0),
                Align2::LEFT_CENTER,
                &octave.to_string(),
                &theme.typography.heading(1.0).color(LCD),
            );
        }
        None => {
            ui.text(
                note_area.center(),
                Align2::CENTER_CENTER,
                "--",
                &big.color(alpha(LCD, 0.25)),
            );
        }
    }
    {
        let x = scale.left() - 5.0;
        ui.painter().line_segment(
            [
                Pos2::new(x, rect.top() + 8.0),
                Pos2::new(x, rect.bottom() - 8.0),
            ],
            Stroke::new(1.0, alpha(LCD, 0.15)),
        );
    }

    // the curved scale: green in tune, through yellow, to red at the ends
    // a shallow arc: its top near the display's top, its ends well inside
    let radius = scale.width() * 1.15;
    let pivot = Pos2::new(scale.center().x, rect.top() + 16.0 + radius);
    let span = (scale.width() * 0.44 / radius).asin();
    let angle = |cents: f32| -FRAC_PI_2 + cents / 50.0 * span;
    let colour = |cents: f32| {
        let t = (cents.abs() / 50.0).clamp(0.0, 1.0);
        if t < 0.5 {
            mix(LCD, Color32::from_rgb(255, 200, 40), t * 2.0)
        } else {
            mix(Color32::from_rgb(255, 200, 40), MUTE, (t - 0.5) * 2.0)
        }
    };
    let mut painter = ui.painter();
    let steps = 40;
    for i in 0..steps {
        let (c0, c1) = (
            -50.0 + 100.0 * i as f32 / steps as f32,
            -50.0 + 100.0 * (i + 1) as f32 / steps as f32,
        );
        painter.arc(
            pivot,
            radius,
            angle(c0),
            angle(c1),
            Stroke::new(3.0, colour((c0 + c1) / 2.0)),
        );
    }
    for i in 0..=10 {
        let c = -50.0 + i as f32 * 10.0;
        let dir = Vec2::angled(angle(c));
        let len = if i == 5 {
            16.0
        } else if i % 5 == 0 {
            12.0
        } else {
            7.0
        };
        let col = if i == 5 { LCD } else { alpha(colour(c), 0.85) };
        painter.line_segment(
            [
                pivot + dir * (radius + 3.0),
                pivot + dir * (radius + 3.0 + len),
            ],
            Stroke::new(if i % 5 == 0 { 2.0 } else { 1.3 }, col),
        );
    }
    if let Some((_, _, cents)) = reading {
        let c = cents.clamp(-50.0, 50.0);
        let dir = Vec2::angled(angle(c));
        let col = if c.abs() < 5.0 { LCD } else { OUTPUT };
        let from = pivot + dir * (radius - 40.0);
        let to = pivot + dir * (radius + 6.0);
        painter.clipped(rect.shrink(3.0), |p| p.glow_line(from, to, 2.5, col, 1.0));
    }
    let label = small.color(alpha(Color32::WHITE, 0.55));
    for (c, text) in [(-50.0, "-50"), (0.0, "0"), (50.0, "+50")] {
        let at = pivot + Vec2::angled(angle(c)) * (radius - 13.0);
        ui.text(at, Align2::CENTER_CENTER, text, &label);
    }
}

// ---- the modules ---------------------------------------------------------------

fn input(ui: &mut Ui<'_>, v: &View, p: &BassParams, rect: Rect) {
    let body = Module::new("INPUT · GATE").tint(INPUT).show(ui, rect).body;
    let (rest, meter_col) = layout::split_right(body, 16.0, 14.0);
    meter(ui, v.meters.0, meter_col, 12.0);

    let cols = layout::columns_weighted(rest, &[1.15, 1.0], 10.0);
    let (input_knob, gate) = layout::split_bottom(cols[0], 74.0, 4.0);
    Knob::new(&p.input)
        .label("INPUT")
        .accent(INPUT)
        .tooltip("How hot the bass hits the amp")
        .arc(true)
        .show_labelled(ui, input_knob);
    Switch::new(&p.gate_on)
        .label("GATE")
        .accent(INPUT)
        .tooltip("A noise gate: silences hiss and hum when you're not playing")
        .show(ui, Pos2::new(gate.left() + 18.0, gate.top() + 8.0));
    let open = v.status.gate_open() && p.gate_on.value();
    let lamp_at = Pos2::new(gate.left() + 28.0, gate.top() + 52.0);
    lamp(ui, lamp_at, open, OUTPUT);
    caption(
        ui,
        lamp_at + Vec2::new(14.0, 0.0),
        Align2::LEFT_CENTER,
        "OPEN",
    );

    let knobs = layout::rows(cols[1], 2, 6.0);
    knob(&p.gate_threshold, "THRESH", INPUT)
        .tooltip("The noise gate closes below this level")
        .show_labelled(ui, knobs[0]);
    knob(&p.gate_release, "RELEASE", INPUT)
        .tooltip("How quickly the noise gate closes once you stop playing")
        .show_labelled(ui, knobs[1]);
}

fn compressor(ui: &mut Ui<'_>, v: &View, p: &BassParams, rect: Rect) {
    let m = Module::new("COMPRESSOR").tint(COMP).show(ui, rect);
    header_switch(ui, &p.comp_on, COMP, m.header);

    let side = m.body.height().min(196.0);
    let (graph, rest) = layout::split_left(m.body, side + 8.0, 14.0);
    let graph = Rect::from_center_size(graph.center(), Vec2::splat(side));
    curve(ui, p, v.meters.0, graph);
    let (gr, knobs) = layout::split_left(rest, 10.0, 14.0);
    let gr = Rect::from_center_size(gr.center(), Vec2::new(8.0, graph.height() - 10.0));
    let reduction = -v.status.gain_reduction_db();
    Meter::gain_reduction(reduction, 20.0)
        .segments(40)
        .colors([
            (0.0, COMP),
            (0.7, COMP),
            (1.0, Color32::from_rgb(140, 220, 255)),
        ])
        .show(ui, gr);

    let rows = layout::rows(knobs, 2, 4.0);
    let a = layout::columns(rows[0], 3, 4.0);
    let b = layout::columns(rows[1], 3, 4.0);
    let k = |param, label, tip| {
        Knob::new(param)
            .label(label)
            .accent(COMP)
            .arc(true)
            .tooltip(tip)
    };
    k(
        &p.comp_threshold,
        "THRESH",
        "The compressor turns down notes above this level",
    )
    .show_labelled(ui, a[0]);
    k(
        &p.comp_ratio,
        "RATIO",
        "How hard it turns them down: higher evens the notes out more",
    )
    .show_labelled(ui, a[1]);
    k(
        &p.comp_makeup,
        "MAKEUP",
        "Gain after the compressor, to win back the level it took",
    )
    .show_labelled(ui, a[2]);
    k(
        &p.comp_attack,
        "ATTACK",
        "How quickly it clamps down: slower lets each note's pluck through",
    )
    .show_labelled(ui, b[0]);
    k(
        &p.comp_release,
        "RELEASE",
        "How quickly it lets go after a loud note",
    )
    .show_labelled(ui, b[1]);
    k(
        &p.comp_mix,
        "MIX",
        "Blends the compressed sound with the dry: parallel compression",
    )
    .show_labelled(ui, b[2]);
}

/// The compressor's transfer curve, with the input level as a dot on it.
fn curve(ui: &mut Ui<'_>, p: &BassParams, input_db: f32, rect: Rect) {
    let theme = ui.theme().clone();
    theme.skin.display(
        &mut ui.painter(),
        &DisplayLook {
            rect,
            radius: 8.0,
            tint: COMP,
            lit: false,
            state: Interaction::idle(),
        },
        &theme.palette,
    );
    let threshold = p.comp_threshold.value();
    let ratio = p.comp_ratio.value().max(1.0);
    let out_of = |x: f32| {
        let over = x - threshold;
        if over <= -KNEE_DB / 2.0 {
            x
        } else if over >= KNEE_DB / 2.0 {
            threshold + over / ratio
        } else {
            let k = over + KNEE_DB / 2.0;
            x + (1.0 / ratio - 1.0) * k * k / (2.0 * KNEE_DB)
        }
    };
    let area = rect.shrink(12.0);
    let to_px = |x_db: f32, y_db: f32| {
        Pos2::new(
            area.left() + area.width() * (x_db - FLOOR_DB) / -FLOOR_DB,
            area.bottom() - area.height() * (y_db - FLOOR_DB) / -FLOOR_DB,
        )
    };
    let cyan = Color32::from_rgb(40, 220, 255);
    let mut painter = ui.painter();
    for i in 1..6 {
        let db = FLOOR_DB + i as f32 * 10.0;
        let grid = Stroke::new(1.0, alpha(cyan, 0.1));
        painter.line_segment([to_px(db, FLOOR_DB), to_px(db, 0.0)], grid);
        painter.line_segment([to_px(FLOOR_DB, db), to_px(0.0, db)], grid);
    }
    painter.line_segment(
        [to_px(FLOOR_DB, FLOOR_DB), to_px(0.0, 0.0)],
        Stroke::new(1.0, alpha(Color32::WHITE, 0.16)),
    );
    let points: Vec<Pos2> = (0..=60)
        .map(|i| {
            let x = FLOOR_DB + i as f32;
            to_px(x, out_of(x).max(FLOOR_DB))
        })
        .collect();
    painter.fill_under(&points, area.bottom(), alpha(cyan, 0.3), alpha(cyan, 0.02));
    painter.glow_curve(&points, 2.2, cyan, 1.0);
    if p.comp_on.value() && input_db > FLOOR_DB + 1.0 {
        let dot = to_px(input_db, out_of(input_db).max(FLOOR_DB));
        painter.circle_filled(dot, 6.0, alpha(Color32::WHITE, 0.25));
        painter.circle_filled(dot, 3.5, Color32::WHITE);
    }
}

fn drive(ui: &mut Ui<'_>, p: &BassParams, rect: Rect) {
    let m = Module::new("DRIVE").tint(DRIVE).show(ui, rect);
    header_switch(ui, &p.drive_on, DRIVE, m.header);

    let (voicing, rest) = layout::split_top(m.body, 32.0, 6.0);
    Segmented::new(&p.voicing)
        .accent(OUTPUT)
        .tooltip("Tube: warm valve. Grit: rock overdrive. Fuzz: hard clipping. DI: drives the full range, speaker sim built in")
        .show(ui, voicing);
    let (knobs, hint) = layout::split_bottom(rest, 16.0, 10.0);
    let rows = layout::rows(knobs, 2, 2.0);
    let a = layout::columns(rows[0], 3, 4.0);
    let b = layout::columns(rows[1], 3, 4.0);
    let orange = Color32::from_rgb(255, 160, 40);
    let full = Drive::full_range(p.voicing.value());
    knob(&p.drive, "DRIVE", orange)
        .tooltip("How hard the drive is pushed: from warm grit to fuzz")
        .show_labelled(ui, a[0]);
    knob(&p.drive_tone, "TONE", orange)
        .tooltip("Darker or brighter drive")
        .show_labelled(ui, a[1]);
    knob(&p.drive_level, "LEVEL", MUTE)
        .tooltip("The drive's output level")
        .show_labelled(ui, a[2]);
    // DI drives the full range, so the crossover sits out (greyed)
    let (xover_label, xover_accent) = if full {
        ("X-OVER · FULL", Color32::from_rgb(110, 110, 118))
    } else {
        ("X-OVER", MUTE)
    };
    knob(&p.crossover, xover_label, xover_accent)
        .tooltip("Only the highs above this frequency are driven; the lows stay clean and solid")
        .show_labelled(ui, b[0]);
    knob(&p.drive_blend, "BLEND", MUTE)
        .tooltip("The mix of driven and clean signal")
        .show_labelled(ui, b[1]);
    knob(&p.presence, "PRESENCE", orange)
        .tooltip("Bite and clank in the drive's top end")
        .show_labelled(ui, b[2]);
    caption(
        ui,
        hint.center(),
        Align2::CENTER_CENTER,
        if full {
            "Full range drive · speaker sim built in"
        } else {
            "Only the highs above the crossover are driven"
        },
    );
}

fn eq(ui: &mut Ui<'_>, p: &BassParams, rect: Rect) {
    let m = Module::new("EQ").tint(EQ).show(ui, rect);
    header_switch(ui, &p.eq_on, EQ, m.header);

    let rows = layout::rows(m.body, 2, 2.0);
    let gains = layout::columns(rows[0], 4, 6.0);
    let freqs = layout::columns(rows[1], 4, 6.0);
    let bands = [
        (
            &p.bass,
            "BASS",
            "Boosts or cuts the low end",
            &p.high_pass,
            "LO CUT",
            "Cuts the rumble below this frequency",
        ),
        (
            &p.low_mid,
            "LO MID",
            "Boosts or cuts the low mids",
            &p.low_mid_freq,
            "FREQ",
            "Where the low mid band sits",
        ),
        (
            &p.high_mid,
            "HI MID",
            "Boosts or cuts the high mids: growl and definition",
            &p.high_mid_freq,
            "FREQ",
            "Where the high mid band sits",
        ),
        (
            &p.treble,
            "TREBLE",
            "Boosts or cuts the top end",
            &p.low_pass,
            "HI CUT",
            "Cuts the hiss and fizz above this frequency",
        ),
    ];
    for (i, (gain, gain_label, gain_tip, freq, freq_label, freq_tip)) in
        bands.into_iter().enumerate()
    {
        knob(gain, gain_label, BANDS[i])
            .tooltip(gain_tip)
            .bipolar()
            .ticks(11)
            .show_labelled(ui, gains[i]);
        Knob::new(freq)
            .label(freq_label)
            .tooltip(freq_tip)
            .accent(BANDS[i])
            .arc(true)
            .ticks(11)
            .show_labelled(ui, freqs[i]);
    }
}

fn cabinet(ui: &mut Ui<'_>, v: &mut View, p: &BassParams, rect: Rect) {
    let m = Module::new("CABINET").tint(CAB).show(ui, rect);
    speaker_cloth(ui, m.rect.shrink(4.0));
    header_switch(ui, &p.cab_on, CAB, m.header);

    let (choice, rest) = layout::split_top(m.body, 32.0, 12.0);
    Segmented::new(&p.cabinet)
        .accent(CAB)
        .tooltip("The speaker cabinet. User IR plays an impulse response loaded from a file")
        .show(ui, choice);
    let (blend, file) = layout::split_left(rest, 200.0, 20.0);
    Knob::new(&p.cab_blend)
        .label("DI · CAB")
        .accent(CAB)
        .tooltip("The mix of the clean direct signal and the miked cabinet")
        .arc(true)
        .show_labelled(ui, blend);

    caption(
        ui,
        Pos2::new(file.left(), file.top() + 16.0),
        Align2::LEFT_CENTER,
        "USER IR",
    );
    if v.dialog.current_directory().is_none()
        && let Some(folder) = v.shared.path().as_deref().and_then(|p| p.parent())
    {
        v.dialog.set_directory(folder);
    }
    let slot = Rect::from_min_max(
        Pos2::new(file.left(), file.top() + 34.0),
        Pos2::new(file.right(), file.top() + 60.0),
    );
    let (dialog, shared) = (&mut v.dialog, &v.shared);
    let (picked, clear) = ui.egui_in("ir", slot, |ui| {
        ui.horizontal(|ui| {
            let idle = if shared.path().is_some() {
                "Loaded"
            } else {
                "No file"
            };
            let picked = file_slot(ui, dialog, &shared.status(), idle);
            let clear = shared.path().is_some() && ui.small_button("Clear").clicked();
            (picked, clear)
        })
        .inner
    });
    if let Some(path) = picked {
        v.shared.request(Some(path));
        // choosing a file means you want to hear it
        set(ui, &p.cabinet, 1.0);
    }
    if clear {
        v.shared.request(None);
    }
    if p.cabinet.value() == Cabinet::User && v.shared.path().is_none() {
        caption(
            ui,
            Pos2::new(file.left(), slot.bottom() + 18.0),
            Align2::LEFT_CENTER,
            "Choose a file to hear the user cabinet",
        );
    }
}

/// A woven grille-cloth texture over the cabinet's panel.
fn speaker_cloth(ui: &mut Ui<'_>, rect: Rect) {
    let mut painter = ui.painter();
    let dark = Stroke::new(1.0, alpha(Color32::BLACK, 0.22));
    let light = Stroke::new(1.0, alpha(Color32::WHITE, 0.03));
    let inner = rect.shrink(14.0);
    painter.clipped(inner, |p| {
        let mut x = inner.left() - inner.height();
        while x < inner.right() {
            p.line_segment(
                [
                    Pos2::new(x, inner.bottom()),
                    Pos2::new(x + inner.height(), inner.top()),
                ],
                dark,
            );
            p.line_segment(
                [
                    Pos2::new(x, inner.top()),
                    Pos2::new(x + inner.height(), inner.bottom()),
                ],
                dark,
            );
            p.line_segment(
                [
                    Pos2::new(x + 1.5, inner.bottom()),
                    Pos2::new(x + 1.5 + inner.height(), inner.top()),
                ],
                light,
            );
            x += 4.0;
        }
    });
}

fn output(ui: &mut Ui<'_>, v: &View, p: &BassParams, rect: Rect) {
    let body = Module::new("OUTPUT").tint(OUTPUT).show(ui, rect).body;
    let (knob_cell, meter_col) = layout::split_right(body, 14.0, 10.0);
    Knob::new(&p.output)
        .label("LEVEL")
        .accent(OUTPUT)
        .tooltip("Output level")
        .arc(true)
        .show_labelled(ui, knob_cell);
    let meter_col = Rect::from_min_max(
        Pos2::new(meter_col.left(), rect.top() + 22.0),
        Pos2::new(meter_col.right(), meter_col.bottom()),
    );
    meter(ui, v.meters.1, meter_col, 10.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws the panel without a window, to `target/thumpp-editor.png`
    /// (egui's preset bar, undo and file picker aren't drawn).
    #[test]
    #[ignore = "renders on the GPU; run by hand to look at the panel"]
    fn editor_snapshot() {
        let plugin = crate::Thumpp::default();
        let shoot = |name: &str| {
            let mut view = plugin.vello_view();
            view.meters = (-14.0, -9.0);
            view.note = Some((41.4, 0.0));
            let shot =
                ichos::vello::offscreen::render(SIZE, 2.0, theme(), |ui| draw(ui, &mut view));
            if let Some(shot) = shot {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
                shot.save_png(&path).unwrap();
            }
        };
        shoot("target/thumpp-editor.png");
        // and with the DI voicing in, as the DI Driver preset sets it
        let params = plugin.params();
        for (id, value) in [
            ("drive_on", 1.0),
            ("voicing", 3.0),
            ("presence", 3.0),
            ("cab_on", 0.0),
        ] {
            let param = params.list().into_iter().find(|p| p.id() == id).unwrap();
            param.set_normalized(param.normalized_of(value));
        }
        shoot("target/thumpp-editor-di.png");
    }
}

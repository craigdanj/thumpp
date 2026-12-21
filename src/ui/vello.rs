//! The front panel on Ichos's Vello widgets: the skeuomorphic skin in the
//! light Daylight palette.
//!
//! Knobs, switches and choices bind straight to the parameters, so drags
//! reach the host as automation gestures and right-click offers MIDI learn.
//! The preset bar, undo and the IR picker are egui, drawn over the panel.
//! Where the GPU can't be used, the crug panel in [`super`] opens instead.

use super::Panel;
use crate::Shared;
use crate::params::{BassParams, Cabinet};
use crate::status::Status;
use crate::tuner::PitchDetector;
use ichos::PresetLibrary;
use ichos::dsp::monitor::TapReader;
use ichos::gui::{FileDialog, PresetBar, file_slot, undo_buttons};
use ichos::prelude::*;
use ichos::vello::paint::alpha;
use ichos::vello::skin::{ButtonLook, ButtonShape, DisplayLook, Interaction, LedLook};
use ichos::vello::{
    Accent, Align2, Chassis, Color32, Knob, Meter, Module, Palette, Pos2, Rect, Segmented, Stroke,
    Switch, Theme, Ui, Vec2, VelloEditor, caption, layout,
};
use std::sync::Mutex;
use std::time::Instant;

pub const SIZE: (u32, u32) = (1180, 660);

const AMBER: Color32 = Color32::from_rgb(232, 140, 40);
const RED: Color32 = Color32::from_rgb(222, 72, 58);
const GREEN: Color32 = Color32::from_rgb(52, 170, 96);
const BLUE: Color32 = Accent::BLUE;
const VIOLET: Color32 = Color32::from_rgb(150, 100, 230);

/// Lowest level the meters show, in dB.
const FLOOR_DB: f32 = -60.0;
/// How long the tuner keeps showing a note after the signal fades, in s.
const TUNER_HOLD_S: f32 = 0.4;
/// The compressor's soft knee, in dB (as the DSP uses).
const KNEE_DB: f32 = 6.0;

/// The skeuomorphic skin in the Daylight palette.
pub fn theme() -> Theme {
    Theme::skeuomorphic().with_palette(Palette::daylight())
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
    pitch: PitchDetector,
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
            pitch: PitchDetector::new(),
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

        if let Ok(mut tap) = self.tap.try_lock() {
            let pitch = &mut self.pitch;
            tap.drain(|frame| pitch.push(frame[0]));
        }
        if let Some((_, age)) = &mut self.note {
            *age += dt;
        }
        let sr = self.status.sample_rate();
        if sr > 0.0
            && let Some(hz) = self.pitch.detect(sr)
        {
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
        .with_theme(theme())
        .with_fallback(super::editor(panel))
        .boxed()
}

pub(crate) fn draw(ui: &mut Ui<'_>, v: &mut View) {
    v.update();
    let p = v.params.clone();

    let inside = Chassis::new().margin(14.0).show(ui, ui.rect());
    let (bar, rest) = layout::split_top(inside, 72.0, 10.0);
    header(ui, v, &p, bar);
    let rows = layout::rows(rest, 2, 12.0);
    let top = layout::columns_weighted(rows[0], &[300.0, 480.0, 340.0], 12.0);
    input(ui, v, &p, top[0]);
    compressor(ui, v, &p, top[1]);
    drive(ui, &p, top[2]);
    let bottom = layout::columns_weighted(rows[1], &[500.0, 440.0, 180.0], 12.0);
    eq(ui, &p, bottom[0]);
    cabinet(ui, v, &p, bottom[1]);
    output(ui, v, &p, bottom[2]);
}

// ---- small parts ---------------------------------------------------------------

/// A knob with a value arc.
fn knob(ui: &mut Ui<'_>, param: &FloatParam, label: &str, accent: Color32, cell: Rect) {
    Knob::new(param)
        .label(label)
        .accent(accent)
        .arc(true)
        .show_labelled(ui, cell);
}

/// A knob whose arc grows from the middle: for cut/boost.
fn knob_bipolar(ui: &mut Ui<'_>, param: &FloatParam, label: &str, accent: Color32, cell: Rect) {
    Knob::new(param)
        .label(label)
        .accent(accent)
        .arc(true)
        .bipolar()
        .show_labelled(ui, cell);
}

/// An ON switch at the right of a module's header.
fn header_switch(ui: &mut Ui<'_>, param: &BoolParam, accent: Color32, header: Rect) {
    let at = Pos2::new(header.right() - 96.0, header.center().y - 11.0);
    Switch::new(param).label("ON").accent(accent).show(ui, at);
}

/// A lit push-button for an on/off parameter, sent as one gesture.
fn pill(ui: &mut Ui<'_>, param: &BoolParam, text: &str, accent: Color32, rect: Rect) {
    if ui.pressed_in(rect) {
        let host = ui.host();
        host.begin_edit(param);
        host.set_param(param, if param.value() { 0.0 } else { 1.0 });
        host.end_edit(param);
    }
    let theme = ui.theme().clone();
    let look = ButtonLook {
        rect,
        shape: ButtonShape::Pill,
        on: param.value(),
        accent,
        state: Interaction {
            hovered: ui.hovers(rect),
            ..Interaction::idle()
        },
    };
    let ink = theme.skin.button(&mut ui.painter(), &look, &theme.palette);
    ui.text_in(
        rect,
        Align2::CENTER_CENTER,
        text,
        &theme.typography.label().color(ink),
    );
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

/// A vertical dB meter, centred in `rect`, `width` wide.
fn meter(ui: &mut Ui<'_>, db: f32, rect: Rect, width: f32) {
    let bar = Rect::from_center_size(rect.center(), Vec2::new(width, rect.height()));
    Meter::db(db, FLOOR_DB).segments(24).show(ui, bar);
}

// ---- the sections --------------------------------------------------------------

fn header(ui: &mut Ui<'_>, v: &mut View, p: &Arc<BassParams>, bar: Rect) {
    let theme = ui.theme().clone();
    let title = theme.typography.heading(1.9).color(AMBER);
    let name = ui.painter().engraved_text(
        Pos2::new(bar.left() + 6.0, bar.center().y - 8.0),
        Align2::LEFT_CENTER,
        "THUMPP",
        &title,
    );
    caption(
        ui,
        Pos2::new(name.left() + 1.0, name.bottom() + 9.0),
        Align2::LEFT_CENTER,
        "BASS AMPLIFIER",
    );

    // From the right: mute and undo, the tuner, then the presets.
    let (rest, buttons) = layout::split_right(bar, 130.0, 14.0);
    let (rest, tuner_rect) = layout::split_right(rest, 300.0, 18.0);
    tuner(ui, v.note.map(|(hz, _)| hz), tuner_rect);
    let mute = Rect::from_min_size(
        Pos2::new(buttons.center().x - 40.0, buttons.top() + 4.0),
        Vec2::new(80.0, 28.0),
    );
    pill(ui, &p.mute, "MUTE", RED, mute);
    let undo = Rect::from_min_max(
        Pos2::new(buttons.left(), mute.bottom() + 8.0),
        Pos2::new(buttons.right(), mute.bottom() + 32.0),
    );
    ui.egui_in("undo", undo, |ui| {
        ui.horizontal(|ui| undo_buttons(ui, &**p));
    });

    let presets = Rect::from_min_max(
        Pos2::new(name.right() + 32.0, bar.center().y - 12.0),
        Pos2::new(rest.right(), bar.center().y + 12.0),
    );
    let bar_presets = &mut v.presets;
    ui.egui_in("presets", presets, |ui| bar_presets.show(ui, &**p, None));
}

/// The tuner: the note, and a needle for how far off it is.
fn tuner(ui: &mut Ui<'_>, pitch: Option<f32>, rect: Rect) {
    let theme = ui.theme().clone();
    let pal = &theme.palette;
    theme.skin.display(
        &mut ui.painter(),
        &DisplayLook {
            rect,
            radius: 10.0,
            tint: GREEN,
            lit: false,
            state: Interaction::idle(),
        },
        pal,
    );
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let reading = pitch.map(|hz| {
        let midi = 69.0 + 12.0 * (hz / 440.0).log2();
        let note = midi.round();
        let cents = (midi - note) * 100.0;
        let name = NAMES[(note as i32).rem_euclid(12) as usize];
        let octave = (note as i32).div_euclid(12) - 1;
        (format!("{name}{octave}"), cents, hz)
    });
    // the display stays dark in any palette, so its ink is light
    let ink = Color32::from_rgb(225, 230, 236);
    let dim = alpha(ink, 0.45);
    let inner = rect.shrink2(Vec2::new(16.0, 8.0));
    let (note_area, scale) = layout::split_left(inner, 70.0, 14.0);
    let big = theme.typography.heading(1.6);
    let small = theme.typography.scale();
    match &reading {
        Some((name, cents, hz)) => {
            let color = if cents.abs() < 5.0 { GREEN } else { ink };
            ui.text(
                note_area.center() - Vec2::new(0.0, 7.0),
                Align2::CENTER_CENTER,
                name,
                &big.color(color),
            );
            ui.text(
                note_area.center_bottom() - Vec2::new(0.0, 6.0),
                Align2::CENTER_CENTER,
                &format!("{hz:.1} Hz"),
                &small.color(dim),
            );
        }
        None => {
            ui.text(
                note_area.center(),
                Align2::CENTER_CENTER,
                "TUNER",
                &small.color(dim),
            );
        }
    }
    let y = scale.center().y + 2.0;
    let x_of = |c: f32| scale.left() + scale.width() * (c + 50.0) / 100.0;
    {
        let mut painter = ui.painter();
        for i in 0..=10 {
            let c = -50.0 + i as f32 * 10.0;
            let len = if i % 5 == 0 { 14.0 } else { 7.0 };
            let col = if i == 5 { GREEN } else { alpha(ink, 0.5) };
            painter.line_segment(
                [Pos2::new(x_of(c), y - len), Pos2::new(x_of(c), y)],
                Stroke::new(1.5, col),
            );
        }
    }
    for (c, text) in [(-50.0, "-50"), (0.0, "0"), (50.0, "+50")] {
        ui.text(
            Pos2::new(x_of(c), y + 11.0),
            Align2::CENTER_CENTER,
            text,
            &small.color(dim),
        );
    }
    if let Some((_, cents, _)) = reading {
        let x = x_of(cents.clamp(-50.0, 50.0));
        let col = if cents.abs() < 5.0 { GREEN } else { AMBER };
        ui.painter()
            .glow_line(Pos2::new(x, y - 22.0), Pos2::new(x, y + 2.0), 3.0, col, 1.0);
    }
}

fn input(ui: &mut Ui<'_>, v: &View, p: &BassParams, rect: Rect) {
    let body = Module::new("INPUT · GATE").show(ui, rect).body;
    let (rest, meter_col) = layout::split_right(body, 18.0, 12.0);
    meter(ui, v.meters.0, meter_col, 14.0);

    let cols = layout::columns(rest, 2, 8.0);
    let (input_knob, gate) = layout::split_bottom(cols[0], 64.0, 4.0);
    knob(ui, &p.input, "INPUT", AMBER, input_knob);
    let switch_at = Pos2::new(gate.left() + 8.0, gate.top() + 6.0);
    Switch::new(&p.gate_on)
        .label("GATE")
        .accent(GREEN)
        .show(ui, switch_at);
    let open = v.status.gate_open() && p.gate_on.value();
    let lamp_at = Pos2::new(gate.left() + 18.0, gate.top() + 46.0);
    lamp(ui, lamp_at, open, GREEN);
    caption(
        ui,
        lamp_at + Vec2::new(12.0, 0.0),
        Align2::LEFT_CENTER,
        "OPEN",
    );

    let knobs = layout::rows(cols[1], 2, 6.0);
    knob(ui, &p.gate_threshold, "THRESH", GREEN, knobs[0]);
    knob(ui, &p.gate_release, "RELEASE", GREEN, knobs[1]);
}

fn compressor(ui: &mut Ui<'_>, v: &View, p: &BassParams, rect: Rect) {
    let m = Module::new("COMPRESSOR").show(ui, rect);
    header_switch(ui, &p.comp_on, BLUE, m.header);

    let side = m.body.height().min(170.0);
    let (graph, rest) = layout::split_left(m.body, side, 12.0);
    let graph = Rect::from_center_size(graph.center(), Vec2::splat(side));
    curve(ui, p, v.meters.0, graph);
    let (gr, knobs) = layout::split_left(rest, 14.0, 12.0);
    let gr = Rect::from_center_size(gr.center(), Vec2::new(10.0, graph.height()));
    let reduction = -v.status.gain_reduction_db();
    Meter::gain_reduction(reduction, 20.0)
        .segments(20)
        .show(ui, gr);

    let rows = layout::rows(knobs, 2, 4.0);
    let a = layout::columns(rows[0], 3, 4.0);
    let b = layout::columns(rows[1], 3, 4.0);
    knob(ui, &p.comp_threshold, "THRESH", BLUE, a[0]);
    knob(ui, &p.comp_ratio, "RATIO", BLUE, a[1]);
    knob(ui, &p.comp_makeup, "MAKEUP", BLUE, a[2]);
    knob(ui, &p.comp_attack, "ATTACK", BLUE, b[0]);
    knob(ui, &p.comp_release, "RELEASE", BLUE, b[1]);
    knob(ui, &p.comp_mix, "MIX", BLUE, b[2]);
}

/// The compressor's transfer curve, with the input level as a dot on it.
fn curve(ui: &mut Ui<'_>, p: &BassParams, input_db: f32, rect: Rect) {
    let theme = ui.theme().clone();
    theme.skin.display(
        &mut ui.painter(),
        &DisplayLook {
            rect,
            radius: 8.0,
            tint: BLUE,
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
    let area = rect.shrink(10.0);
    let to_px = |x_db: f32, y_db: f32| {
        Pos2::new(
            area.left() + area.width() * (x_db - FLOOR_DB) / -FLOOR_DB,
            area.bottom() - area.height() * (y_db - FLOOR_DB) / -FLOOR_DB,
        )
    };
    let ink = Color32::from_rgb(225, 230, 236);
    let mut painter = ui.painter();
    for i in 1..6 {
        let db = FLOOR_DB + i as f32 * 10.0;
        let grid = Stroke::new(1.0, alpha(ink, 0.08));
        painter.line_segment([to_px(db, FLOOR_DB), to_px(db, 0.0)], grid);
        painter.line_segment([to_px(FLOOR_DB, db), to_px(0.0, db)], grid);
    }
    // the unity line, and the threshold
    painter.line_segment(
        [to_px(FLOOR_DB, FLOOR_DB), to_px(0.0, 0.0)],
        Stroke::new(1.0, alpha(ink, 0.18)),
    );
    painter.line_segment(
        [to_px(threshold, FLOOR_DB), to_px(threshold, 0.0)],
        Stroke::new(1.0, alpha(BLUE, 0.45)),
    );
    let points: Vec<Pos2> = (0..=60)
        .map(|i| {
            let x = FLOOR_DB + i as f32;
            to_px(x, out_of(x).max(FLOOR_DB))
        })
        .collect();
    painter.fill_under(&points, area.bottom(), alpha(BLUE, 0.22), alpha(BLUE, 0.0));
    painter.glow_curve(&points, 2.0, BLUE, 1.0);
    if p.comp_on.value() && input_db > FLOOR_DB + 1.0 {
        let dot = to_px(input_db, out_of(input_db).max(FLOOR_DB));
        painter.circle_filled(dot, 6.0, alpha(Color32::WHITE, 0.25));
        painter.circle_filled(dot, 3.5, Color32::WHITE);
    }
}

fn drive(ui: &mut Ui<'_>, p: &BassParams, rect: Rect) {
    let m = Module::new("DRIVE").show(ui, rect);
    header_switch(ui, &p.drive_on, RED, m.header);

    let (voicing, rest) = layout::split_top(m.body, 28.0, 8.0);
    Segmented::new(&p.voicing).accent(RED).show(ui, voicing);
    let (knobs, hint) = layout::split_bottom(rest, 16.0, 8.0);
    let rows = layout::rows(knobs, 2, 4.0);
    let a = layout::columns(rows[0], 3, 4.0);
    // the second row's two knobs sit centred under the first row's three
    let inset = (a[0].width() + 4.0) / 2.0;
    let b = layout::columns(rows[1].shrink2(Vec2::new(inset, 0.0)), 2, 4.0);
    knob(ui, &p.drive, "DRIVE", RED, a[0]);
    knob(ui, &p.drive_tone, "TONE", RED, a[1]);
    knob(ui, &p.drive_level, "LEVEL", RED, a[2]);
    knob(ui, &p.crossover, "X-OVER", AMBER, b[0]);
    knob(ui, &p.drive_blend, "BLEND", RED, b[1]);
    caption(
        ui,
        hint.center(),
        Align2::CENTER_CENTER,
        "Only the highs above the crossover are driven",
    );
}

fn eq(ui: &mut Ui<'_>, p: &BassParams, rect: Rect) {
    let m = Module::new("EQ").show(ui, rect);
    header_switch(ui, &p.eq_on, AMBER, m.header);

    let rows = layout::rows(m.body, 2, 4.0);
    let gains = layout::columns(rows[0], 4, 6.0);
    let freqs = layout::columns(rows[1], 4, 6.0);
    knob_bipolar(ui, &p.bass, "BASS", AMBER, gains[0]);
    knob_bipolar(ui, &p.low_mid, "LO MID", AMBER, gains[1]);
    knob_bipolar(ui, &p.high_mid, "HI MID", AMBER, gains[2]);
    knob_bipolar(ui, &p.treble, "TREBLE", AMBER, gains[3]);
    knob(ui, &p.high_pass, "LO CUT", AMBER, freqs[0]);
    knob(ui, &p.low_mid_freq, "FREQ", AMBER, freqs[1]);
    knob(ui, &p.high_mid_freq, "FREQ", AMBER, freqs[2]);
    knob(ui, &p.low_pass, "HI CUT", AMBER, freqs[3]);
}

fn cabinet(ui: &mut Ui<'_>, v: &mut View, p: &BassParams, rect: Rect) {
    let m = Module::new("CABINET").show(ui, rect);
    header_switch(ui, &p.cab_on, VIOLET, m.header);

    let (choice, rest) = layout::split_top(m.body, 28.0, 10.0);
    Segmented::new(&p.cabinet).accent(VIOLET).show(ui, choice);
    let (blend, file) = layout::split_left(rest, 130.0, 14.0);
    knob(ui, &p.cab_blend, "DI · CAB", VIOLET, blend);

    caption(
        ui,
        Pos2::new(file.left(), file.top() + 14.0),
        Align2::LEFT_CENTER,
        "USER IR",
    );
    if v.dialog.current_directory().is_none()
        && let Some(folder) = v.shared.path().as_deref().and_then(|p| p.parent())
    {
        v.dialog.set_directory(folder);
    }
    let slot = Rect::from_min_max(
        Pos2::new(file.left(), file.top() + 30.0),
        Pos2::new(file.right(), file.top() + 56.0),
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
        let host = ui.host();
        host.begin_edit(&p.cabinet);
        host.set_param(&p.cabinet, 1.0);
        host.end_edit(&p.cabinet);
    }
    if clear {
        v.shared.request(None);
    }
    if p.cabinet.value() == Cabinet::User && v.shared.path().is_none() {
        caption(
            ui,
            Pos2::new(file.left(), slot.bottom() + 16.0),
            Align2::LEFT_CENTER,
            "Choose a file to hear the user cabinet",
        );
    }
}

fn output(ui: &mut Ui<'_>, v: &View, p: &BassParams, rect: Rect) {
    let body = Module::new("OUTPUT").show(ui, rect).body;
    let (knob_cell, meter_col) = layout::split_right(body, 18.0, 8.0);
    knob(ui, &p.output, "LEVEL", AMBER, knob_cell);
    meter(ui, v.meters.1, meter_col, 14.0);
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
        let mut view = plugin.vello_view();
        view.meters = (-14.0, -9.0);
        view.note = Some((41.4, 0.0));
        let shot = ichos::vello::offscreen::render(SIZE, 2.0, theme(), |ui| draw(ui, &mut view));
        if let Some(shot) = shot {
            let path =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/thumpp-editor.png");
            shot.save_png(&path).unwrap();
        }
    }
}

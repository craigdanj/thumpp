//! The amp's front panel, built with crug: one module per section in
//! signal order, a tuner and the presets in the header. The editor opens
//! the Vello panel in [`vello`]; this one is its fallback where the GPU
//! can't be used (or with `ICHOS_GUI=egui`).

pub mod controls;
pub mod vello;

use crate::Shared;
use crate::dsp::drive::Drive;
use crate::params::BassParams;
use crate::status::Status;
use crate::tuner;
use controls::{knob, pill, segmented, send};
use crug::prelude::*;
use ichos::PresetLibrary;
use ichos::dsp::PitchDetector;
use ichos::dsp::monitor::TapReader;
use ichos::gui::egui::{self, Align2, Color32, FontId, Ui, Vec2};
use ichos::gui::{EguiEditor, FileDialog, PresetBar, file_slot, undo_buttons};
use ichos::params::Param;
use ichos::prelude::*;
use std::sync::Mutex;
use std::time::Duration;

pub const SIZE: (u32, u32) = (1180, 660);

const AMBER: Color32 = Color32::from_rgb(255, 170, 70);
const RED: Color32 = Color32::from_rgb(240, 90, 70);
const GREEN: Color32 = Color32::from_rgb(120, 210, 140);
const BLUE: Color32 = Color32::from_rgb(110, 170, 255);
const VIOLET: Color32 = Color32::from_rgb(190, 140, 255);

/// Lowest level the meters show, in dB.
const FLOOR_DB: f32 = -60.0;
/// How long the tuner keeps showing a note after the signal fades, in s.
const TUNER_HOLD_S: f64 = 0.4;

fn to_db(x: f32) -> f32 {
    20.0 * x.max(1e-6).log10()
}

/// Everything the panel keeps between frames.
pub struct Panel {
    params: Arc<BassParams>,
    status: Arc<Status>,
    shared: Arc<Shared>,
    tap: Option<Arc<Mutex<TapReader>>>,
    presets: PresetBar,
    dialog: FileDialog,
    /// Made once the sample rate is known.
    pitch: Option<PitchDetector>,
    /// The last pitch found, and when.
    note: Option<(f32, f64)>,
    /// Meter levels in dB, falling smoothly.
    meters: (f32, f32),
}

impl Panel {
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
            tap: Some(tap),
            presets: PresetBar::new(library),
            dialog: FileDialog::new("Load cabinet impulse response")
                .filter("Audio", &["wav", "flac", "aif", "aiff"]),
            pitch: None,
            note: None,
            meters: (FLOOR_DB, FLOOR_DB),
        }
    }

    fn theme() -> Theme {
        Theme::skeuomorphic().with_palette(Palette::graphite())
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let theme = Self::theme();
        theme.apply_to_egui(ui.ctx());
        crug::set_theme(ui.ctx(), theme.clone());
        ui.ctx().request_repaint_after(Duration::from_millis(33));
        self.update_meters(ui);
        self.update_tuner(ui);

        let rect = ui.max_rect();
        ui.painter()
            .rect_filled(rect, 0.0, theme.palette.background);
        ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);

        Chassis::new().margin(18).radius(22.0).show(ui, |ui| {
            ui.set_width(ui.available_width() - 6.0);
            self.header(ui);
            ui.horizontal_top(|ui| {
                self.input(ui);
                self.compressor(ui);
                self.drive(ui);
            });
            ui.horizontal_top(|ui| {
                self.eq(ui);
                self.cabinet(ui);
                self.output(ui);
            });
        });
    }

    fn update_meters(&mut self, ui: &Ui) {
        let dt = ui.input(|i| i.unstable_dt).min(0.1);
        let (input, output) = self.status.take_levels();
        let fall = 30.0 * dt; // dB per frame at 30 dB/s
        let follow = |shown: f32, peak: f32| to_db(peak).max(shown - fall).max(FLOOR_DB);
        self.meters = (follow(self.meters.0, input), follow(self.meters.1, output));
    }

    fn update_tuner(&mut self, ui: &Ui) {
        let sr = self.status.sample_rate();
        if sr > 0.0
            && self
                .pitch
                .as_ref()
                .is_none_or(|p| p.sample_rate() != f64::from(sr))
        {
            self.pitch = Some(tuner::detector(sr));
        }
        if let Some(tap) = &self.tap
            && let Ok(mut tap) = tap.try_lock()
        {
            let pitch = &mut self.pitch;
            tap.drain(|frame| {
                if let Some(pitch) = pitch {
                    pitch.push(frame[0]);
                }
            });
        }
        let now = ui.input(|i| i.time);
        if let Some(hz) = self.pitch.as_mut().and_then(PitchDetector::detect) {
            // glide a little so the needle doesn't jitter
            let hz = match self.note {
                Some((old, _)) if (hz / old - 1.0).abs() < 0.03 => old + (hz - old) * 0.35,
                _ => hz,
            };
            self.note = Some((hz, now));
        }
        if self.note.is_some_and(|(_, at)| now - at > TUNER_HOLD_S) {
            self.note = None;
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(170.0, 34.0), egui::Sense::hover());
                let p = ui.painter();
                let font = FontId::proportional(28.0);
                p.text(
                    r.left_center() + Vec2::new(2.0, 1.5),
                    Align2::LEFT_CENTER,
                    "THUMPP",
                    font.clone(),
                    Color32::from_black_alpha(160),
                );
                p.text(r.left_center(), Align2::LEFT_CENTER, "THUMPP", font, AMBER);
                ui.label(
                    egui::RichText::new("BASS AMPLIFIER")
                        .size(11.0)
                        .color(crug::theme(ui.ctx()).palette.text_dim),
                );
            });
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.add_space(14.0);
                self.presets.show(ui, &*self.params, None);
            });
            let tuner_w = 250.0;
            ui.add_space((ui.available_width() - tuner_w - 150.0).max(0.0));
            ui.add(crug::Tuner::new(self.note.map(|(hz, _)| hz)).size(Vec2::new(tuner_w, 76.0)));
            ui.vertical(|ui| {
                ui.add_space(6.0);
                pill(ui, &self.params.mute, "MUTE", RED, Vec2::new(64.0, 26.0));
                ui.add_space(4.0);
                undo_buttons(ui, &*self.params);
            });
        });
    }

    fn input(&mut self, ui: &mut Ui) {
        let p = self.params.clone();
        let gate_open = self.status.gate_open() && p.gate_on.value();
        Module::new("INPUT  ·  GATE").show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    knob(ui, &p.input, "INPUT", AMBER, false);
                    ui.add_space(6.0);
                    pill(ui, &p.gate_on, "GATE", GREEN, Vec2::new(56.0, 24.0));
                    ui.horizontal(|ui| {
                        lamp(ui, gate_open, GREEN);
                        ui.label(egui::RichText::new("OPEN").size(10.0));
                    });
                });
                ui.vertical(|ui| {
                    knob(ui, &p.gate_threshold, "THRESH", GREEN, false);
                    knob(ui, &p.gate_release, "RELEASE", GREEN, true);
                });
                ui.add(
                    Meter::db(self.meters.0, FLOOR_DB)
                        .size(Vec2::new(12.0, 190.0))
                        .segments(24),
                );
            });
        });
    }

    fn compressor(&mut self, ui: &mut Ui) {
        let p = self.params.clone();
        let header_p = p.clone();
        let gr = -self.status.gain_reduction_db();
        let input_db = self.meters.0;
        Module::new("COMPRESSOR")
            .header(move |ui| {
                pill(ui, &header_p.comp_on, "ON", BLUE, Vec2::new(40.0, 22.0));
            })
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    // drag the threshold, scroll for the ratio
                    let mut threshold = p.comp_threshold.value();
                    let mut ratio = p.comp_ratio.value();
                    let response = ui.add(
                        CompressorCurve::new(&mut threshold, &mut ratio)
                            .knee(6.0)
                            .floor(FLOOR_DB)
                            .input_level(input_db)
                            .size(Vec2::new(150.0, 150.0))
                            .accent(BLUE),
                    );
                    let range = p.comp_threshold.range();
                    let threshold = threshold.clamp(range.min(), range.max());
                    let range = p.comp_ratio.range();
                    let ratio = ratio.clamp(range.min(), range.max());
                    if threshold != p.comp_threshold.value() || response.drag_stopped() {
                        send(
                            ui,
                            &response,
                            &p.comp_threshold,
                            p.comp_threshold.normalized_of(threshold),
                        );
                    }
                    if ratio != p.comp_ratio.value() {
                        send(
                            ui,
                            &response,
                            &p.comp_ratio,
                            p.comp_ratio.normalized_of(ratio),
                        );
                    }
                    ui.add(
                        Meter::gain_reduction(gr, 20.0)
                            .size(Vec2::new(10.0, 150.0))
                            .segments(20),
                    );
                    egui::Grid::new("comp")
                        .spacing(Vec2::new(8.0, 6.0))
                        .show(ui, |ui| {
                            knob(ui, &p.comp_threshold, "THRESH", BLUE, false);
                            knob(ui, &p.comp_ratio, "RATIO", BLUE, true);
                            knob(ui, &p.comp_makeup, "MAKEUP", BLUE, false);
                            ui.end_row();
                            knob(ui, &p.comp_attack, "ATTACK", BLUE, true);
                            knob(ui, &p.comp_release, "RELEASE", BLUE, true);
                            knob(ui, &p.comp_mix, "MIX", BLUE, false);
                            ui.end_row();
                        });
                });
            });
    }

    fn drive(&mut self, ui: &mut Ui) {
        let p = self.params.clone();
        let header_p = p.clone();
        Module::new("DRIVE")
            .header(move |ui| {
                pill(ui, &header_p.drive_on, "ON", RED, Vec2::new(40.0, 22.0));
            })
            .show(ui, |ui| {
                segmented(ui, &p.voicing, &["TUBE", "GRIT", "FUZZ", "DI"], RED, 46.0);
                egui::Grid::new("drive")
                    .spacing(Vec2::new(8.0, 6.0))
                    .show(ui, |ui| {
                        knob(ui, &p.drive, "DRIVE", RED, false);
                        knob(ui, &p.drive_tone, "TONE", RED, true);
                        knob(ui, &p.drive_level, "LEVEL", RED, false);
                        ui.end_row();
                        knob(ui, &p.crossover, "X-OVER", AMBER, true);
                        knob(ui, &p.drive_blend, "BLEND", RED, false);
                        knob(ui, &p.presence, "PRESENCE", RED, true);
                        ui.end_row();
                    });
                hint(
                    ui,
                    if Drive::full_range(p.voicing.value()) {
                        "DI drives the full range, with a speaker sim."
                    } else {
                        "Only the highs above the crossover are driven."
                    },
                );
            });
    }

    fn eq(&mut self, ui: &mut Ui) {
        let p = self.params.clone();
        let header_p = p.clone();
        Module::new("EQ")
            .header(move |ui| {
                pill(ui, &header_p.eq_on, "ON", AMBER, Vec2::new(40.0, 22.0));
            })
            .show(ui, |ui| {
                egui::Grid::new("eq")
                    .spacing(Vec2::new(10.0, 6.0))
                    .show(ui, |ui| {
                        knob(ui, &p.bass, "BASS", AMBER, false);
                        knob(ui, &p.low_mid, "LO MID", AMBER, false);
                        knob(ui, &p.high_mid, "HI MID", AMBER, false);
                        knob(ui, &p.treble, "TREBLE", AMBER, false);
                        ui.end_row();
                        knob(ui, &p.high_pass, "LO CUT", AMBER, true);
                        knob(ui, &p.low_mid_freq, "FREQ", AMBER, true);
                        knob(ui, &p.high_mid_freq, "FREQ", AMBER, true);
                        knob(ui, &p.low_pass, "HI CUT", AMBER, true);
                        ui.end_row();
                    });
            });
    }

    fn cabinet(&mut self, ui: &mut Ui) {
        let p = self.params.clone();
        let header_p = p.clone();
        Module::new("CABINET")
            .header(move |ui| {
                pill(ui, &header_p.cab_on, "ON", VIOLET, Vec2::new(40.0, 22.0));
            })
            .show(ui, |ui| {
                segmented(
                    ui,
                    &p.cabinet,
                    &["4x10", "8x10", "1x15", "2x12", "USER"],
                    VIOLET,
                    52.0,
                );
                ui.horizontal_top(|ui| {
                    knob(ui, &p.cab_blend, "DI · CAB", VIOLET, false);
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("User IR (or drop a file here)").size(11.0));
                        if self.dialog.current_directory().is_none()
                            && let Some(folder) =
                                self.shared.path().as_deref().and_then(|p| p.parent())
                        {
                            self.dialog.set_directory(folder);
                        }
                        ui.horizontal(|ui| {
                            let idle = if self.shared.path().is_some() {
                                "Loaded"
                            } else {
                                "No file"
                            };
                            if let Some(path) =
                                file_slot(ui, &mut self.dialog, &self.shared.status(), idle)
                            {
                                self.shared.request(Some(path));
                                // choosing a file means you want to hear it
                                select_user_cab(ui, &p);
                            }
                            if self.shared.path().is_some() && ui.small_button("Clear").clicked() {
                                self.shared.request(None);
                            }
                        });
                    });
                });
            });
    }

    fn output(&mut self, ui: &mut Ui) {
        let p = self.params.clone();
        Module::new("OUTPUT").show(ui, |ui| {
            ui.horizontal_top(|ui| {
                knob(ui, &p.output, "OUTPUT", AMBER, false);
                ui.add(
                    Meter::db(self.meters.1, FLOOR_DB)
                        .size(Vec2::new(12.0, 120.0))
                        .segments(20),
                );
            });
        });
    }
}

/// Switches the cabinet selector to the user IR.
fn select_user_cab(ui: &Ui, p: &BassParams) {
    let host = ichos::gui::gui_host(ui.ctx());
    host.begin_edit(&p.cabinet);
    host.set_param(&p.cabinet, 1.0);
    host.end_edit(&p.cabinet);
}

/// A small status light.
fn lamp(ui: &mut Ui, on: bool, color: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), egui::Sense::hover());
    let p = ui.painter();
    let c = r.center();
    if on {
        crug::paint::soft_circle(p, c, 6.0, crug::paint::alpha(color, 0.5), 6.0);
        p.circle_filled(c, 4.5, color);
    } else {
        p.circle_filled(c, 4.5, Color32::from_gray(50));
    }
}

fn hint(ui: &mut Ui, text: &str) {
    let dim = crug::theme(ui.ctx()).palette.text_dim;
    ui.label(egui::RichText::new(text).size(10.5).color(dim));
}

/// The editor: the panel in a window or a host's plugin view.
pub fn editor(panel: Panel) -> Box<dyn Editor> {
    EguiEditor::new(SIZE, panel, |ui, panel| panel.show(ui)).boxed()
}

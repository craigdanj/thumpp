//! Thumpp: a bass amp and effects rack.
//!
//! One mono input (a bass, straight from the instrument or a DI box) runs
//! through a noise gate, a compressor, a crossover drive that distorts only
//! the highs, a four-band EQ and a speaker cabinet blended with the direct
//! signal, and comes out on both sides of a stereo output. A tuner reads the
//! input, and a mute switch silences the output while tuning.
//!
//! Runs as a desktop app (`cargo run`) and as a CLAP, VST3 and LV2 plugin
//! (`cargo ichos bundle thumpp --release`).

pub mod dsp;
pub mod params;
pub mod status;
pub mod tuner;
pub mod ui;

use dsp::Amp;
use ichos::dsp::CabinetIr;
use ichos::dsp::monitor::{TapReader, TapWriter, audio_tap};
use ichos::prelude::*;
use ichos::{LoadReceiver, LoadStatus, Loader, PluginState, Preset, loader};
use params::BassParams;
use status::Status;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

pub use params::{Cabinet, Voicing};

/// What the editor, the saved state and the audio thread share about the
/// user's impulse response.
#[derive(Debug)]
pub struct Shared {
    loader: Loader<CabinetIr>,
    /// The chosen IR file, if any.
    path: Mutex<Option<PathBuf>>,
    /// The rate IRs are prepared at; 0 until the first `prepare`.
    sample_rate: AtomicU32,
}

impl Shared {
    /// Loads `path` on the loader's thread (or forgets the user IR for `None`).
    pub fn request(&self, path: Option<PathBuf>) {
        *self.path.lock().unwrap_or_else(|e| e.into_inner()) = path.clone();
        let sr = self.sample_rate.load(Ordering::Acquire);
        let Some(path) = path else { return };
        if sr == 0 {
            return; // `prepare` loads it once the sample rate is known
        }
        let label = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        self.loader
            .load(label, move || dsp::cab::load_user_ir(&path, sr));
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.path.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn status(&self) -> LoadStatus {
        self.loader.status()
    }
}

/// Saves the user IR's path with the host's project.
struct SavedState(Arc<Shared>);

impl PluginState for SavedState {
    fn save(&self) -> Vec<u8> {
        self.0
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into_bytes()
    }

    fn load(&self, data: &[u8]) -> bool {
        let Ok(text) = std::str::from_utf8(data) else {
            return false;
        };
        self.0
            .request((!text.is_empty()).then(|| PathBuf::from(text)));
        true
    }
}

pub struct Thumpp {
    params: Arc<BassParams>,
    status: Arc<Status>,
    shared: Arc<Shared>,
    receiver: LoadReceiver<CabinetIr>,
    amp: Option<Box<Amp>>,
    /// The input, for the tuner.
    tap: TapWriter,
    /// The editor's end of the tap (only editors lock it, never the audio thread).
    tap_reader: Arc<Mutex<TapReader>>,
}

impl Default for Thumpp {
    fn default() -> Self {
        let (loader, receiver) = loader();
        let (tap, tap_reader) = audio_tap(1, 32_768);
        Self {
            params: Arc::new(BassParams::default()),
            status: Arc::new(Status::default()),
            shared: Arc::new(Shared {
                loader,
                path: Mutex::new(None),
                sample_rate: AtomicU32::new(0),
            }),
            receiver,
            amp: None,
            tap,
            tap_reader: Arc::new(Mutex::new(tap_reader)),
        }
    }
}

impl Thumpp {
    pub fn shared(&self) -> Arc<Shared> {
        self.shared.clone()
    }

    /// The Vello panel's state.
    fn vello_view(&self) -> ui::vello::View {
        ui::vello::View::new(
            self.params.clone(),
            self.status.clone(),
            self.shared.clone(),
            self.tap_reader.clone(),
            ichos::PresetLibrary::new(&Self::INFO, factory_presets()),
        )
    }
}

fn factory_presets() -> Vec<Preset> {
    [
        include_str!("../presets/init.ichospreset"),
        include_str!("../presets/clean-di.ichospreset"),
        include_str!("../presets/vintage-fifteen.ichospreset"),
        include_str!("../presets/rock-grit.ichospreset"),
        include_str!("../presets/di-driver.ichospreset"),
        include_str!("../presets/fuzz-wall.ichospreset"),
        include_str!("../presets/slap.ichospreset"),
        include_str!("../presets/dub.ichospreset"),
    ]
    .iter()
    .map(|text| Preset::parse(text).expect("factory presets are valid"))
    .collect()
}

impl Plugin for Thumpp {
    const INFO: PluginInfo = PluginInfo {
        name: "Thumpp",
        vendor: "Thumpp",
        id: "audio.thumpp.bass-amp",
        version: env!("CARGO_PKG_VERSION"),
        // a bass is mono; the output is stereo so it drops into any track
        input_channels: 1,
        output_channels: 2,
        ..PluginInfo::effect()
    };
    type Params = BassParams;

    fn params(&self) -> Arc<BassParams> {
        self.params.clone()
    }

    fn prepare(&mut self, config: &ProcessConfig) -> bool {
        let sr = config.sample_rate.round() as u32;
        self.shared.sample_rate.store(sr, Ordering::Release);
        self.status.set_sample_rate(config.sample_rate as f32);
        self.amp = Some(Box::new(Amp::new(config.sample_rate, &self.params)));
        // anything still waiting was made for the old settings
        while self.receiver.try_recv().is_some() {}
        if let Some(path) = self.shared.path() {
            self.shared.request(Some(path));
        }
        true
    }

    fn reset(&mut self) {
        if let Some(amp) = &mut self.amp {
            amp.reset();
        }
    }

    fn latency_samples(&self) -> u32 {
        self.amp.as_ref().map_or(0, |a| a.latency() as u32)
    }

    fn tail(&self) -> Tail {
        // the cabinet's ring and the gate's release
        let sr = self.shared.sample_rate.load(Ordering::Acquire) as f64;
        Tail::Samples((f64::from(dsp::cab::MAX_USER_IR_SECONDS) * sr) as u32 + (0.5 * sr) as u32)
    }

    fn process(
        &mut self,
        buffer: &mut Buffer<'_, '_>,
        _: &mut ProcessContext<'_>,
    ) -> ProcessStatus {
        let Self {
            params,
            status,
            receiver,
            amp,
            tap,
            ..
        } = self;
        let Some(amp) = amp else {
            return ProcessStatus::Error("not prepared");
        };
        if buffer.channel_count() == 0 {
            return ProcessStatus::Normal;
        }
        if let Some(ir) = receiver.try_recv()
            && let Some(unplayed) = amp.cabs.load(dsp::cab::USER, ir)
        {
            receiver.retire(unplayed);
        }
        if let Some(old) = amp.cabs.take_retired() {
            receiver.retire(old); // freed on the loader's thread
        }

        let mut input_peak = 0.0f32;
        let samples = buffer.channel_mut(0);
        amp.process(params, samples, |x| {
            tap.write(&[x]);
            input_peak = x.iter().fold(input_peak, |m, s| m.max(s.abs()));
        });
        let output_peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        buffer.copy_to_all(0);

        status.set_levels(input_peak, output_peak);
        status.set_dynamics(amp.readings.gain_reduction_db, amp.readings.gate_open);
        ProcessStatus::Normal
    }

    fn state(&mut self) -> Option<Arc<dyn PluginState>> {
        Some(Arc::new(SavedState(self.shared.clone())))
    }

    fn factory_presets() -> Vec<Preset> {
        factory_presets()
    }

    fn editor(&mut self) -> Option<Box<dyn Editor>> {
        let library = ichos::PresetLibrary::new(&Self::INFO, Self::factory_presets());
        let fallback = ui::Panel::new(
            self.params.clone(),
            self.status.clone(),
            self.shared.clone(),
            self.tap_reader.clone(),
            library,
        );
        Some(ui::vello::editor(self.vello_view(), fallback))
    }
}

ichos::clap::export_clap!(Thumpp);
ichos::vst3::export_vst3!(Thumpp);
ichos::lv2::export_lv2!(Thumpp);

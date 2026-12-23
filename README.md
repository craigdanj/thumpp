# Thumpp

A bass amp and effects rack, built with [Ichos](https://github.com/craigdanj/Ichos)
and [crug](../crug). One crate builds a stand-alone desktop app and CLAP, VST3
and LV2 plugins (and an Audio Unit on macOS).

Plug a bass in (mono in, stereo out) and it runs through:

| Section | What it does |
|---|---|
| **Input · Gate** | Input gain and meter; a fast noise gate with hold and hysteresis, so slap and staccato stay tight without chattering |
| **Compressor** | Threshold, ratio, attack, release, makeup and a dry/wet **mix** for parallel compression; a drag-to-edit transfer curve and gain-reduction meter |
| **Drive** | Tube, Grit or Fuzz, applied **only above the crossover** (50–500 Hz) so the low end stays clean and solid; or **DI**, a tube preamp in a DI box that drives the full range and ends in a speaker sim, for going straight to the desk with the cabinet off. Tone, level, blend and presence (a top shelf on the driven sound only). The clipper runs 4× oversampled |
| **EQ** | Bass shelf, sweepable low-mid and high-mid, treble shelf, low cut and high cut |
| **Cabinet** | 4x10, 8x10, 1x15 and 2x12 cabinets (synthesised impulse responses) or your own IR file, blended with the direct signal (**DI · Cab**) |
| **Output** | Output level and meter; **Mute** silences the output for tuning |

A **tuner** in the header reads the input all the time (from a 5-string's low B up).
Eight factory presets: Init, Clean DI, Vintage 15, Rock Grit, DI Driver, Fuzz Wall, Slap and Dub.

Each section's switch crossfades, cabinet changes crossfade, and the
latency (the drive's oversampling filters, about 1 ms) is reported to the
host and never changes.

The window is resizable: drag its corner and the whole panel scales to fit,
keeping its shape, down to 75% of its full size.

## Building

It expects `Ichos` and `crug` checked out next to it (`../Ichos`, `../crug`).

```sh
cargo run --release                     # the stand-alone app
cargo run --release -- --list-devices   # pick your audio interface with --input / --output
cargo test                              # unit tests and offline renders in tests/
tools/bundle-macos.sh                   # target/bundle/Thumpp.app (asks for input access)
cargo ichos bundle thumpp --release     # plugins, in target/bundled
cargo ichos install thumpp --release    # bundle and copy to your plugin folders
cargo ichos validate thumpp             # check them with the format validators
```

## Where things are

- `src/params.rs`: every control, in signal order.
- `src/dsp/`: the chain (`mod.rs`), the Linkwitz-Riley crossover, the
  oversampled drive and the built-in cabinets. The gate, and the stage that
  plays and fades between cabinets, are Ichos's.
- `src/tuner.rs`: sets up Ichos's pitch detector for a bass; it runs on the
  editor's thread.
- `src/ui/vello.rs`: the front panel, drawn on the GPU with Ichos's Vello
  widgets (the chroma-metallic skin on a navy chassis, a colour per section).
  `cargo test editor_snapshot -- --ignored` draws it to
  `target/thumpp-editor.png`.
- `src/ui/mod.rs`: the crug panel, opened where the GPU can't be used (or
  with `ICHOS_GUI=egui`).
- `presets/`: factory presets, built in with `include_str!`.
- `tests/plugin.rs`: offline renders that check the sound and, in debug
  builds, that `process` never allocates.

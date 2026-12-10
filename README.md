# Fader

A pattern-based digital audio workstation, written in
Rust for Ubuntu (it also builds and runs on Windows). It works with a Novation
FLkey Mini, or any class-compliant MIDI keyboard, out of the box.

## What it does

- **Channel rack** with a step sequencer: mute, pan, volume, mixer routing, 1 to 8 bars per pattern.
- **Piano roll** per channel: click to add, drag to move, drag the right edge to resize, right-click to delete.
- **Playlist**: arrange patterns on 12 tracks; **PAT** plays the current pattern and **SONG** the whole playlist.
- **Mixer**: master plus 8 inserts, each with a low-pass filter, tempo-synced delay and reverb, and level meters.
- **Instruments**: a sampler (WAV, FLAC, OGG, MP3) and a three-oscillator synth.
- **Browser** over your sample folders with search; click to preview, double-click to add as a channel.
- **MIDI**: keys play the selected channel, pads on MIDI channel 10 play rack channels, MIDI learn for knobs and buttons, and recording of played notes into the pattern.
- Save / open `.fader` projects (JSON), undo / redo, export to WAV.

## Keys

| Key | Action |
| --- | --- |
| Space | Play / stop |
| L | Switch pattern / song mode |
| F6, F7, F9 | Channel rack, piano roll, mixer |
| Z S X D C … and Q 2 W 3 E … | Play notes on the selected channel |
| Ctrl+Z, Ctrl+Y | Undo, redo |
| Ctrl+S, Ctrl+O, Ctrl+N | Save, open, new |

## Build on Ubuntu

```bash
sudo apt install build-essential pkg-config libasound2-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
cargo run --release -p fader-app
```

File dialogs use the desktop portal (`xdg-desktop-portal`), which Ubuntu
desktop has by default. To let Fader use the audio device without `sudo`,
your user should be in the `audio` group if you use plain ALSA; PipeWire
needs nothing extra.

## Samples

Fader looks for samples in `~/Fader/Library`. Add other folders with **File > Add sample folder**.

Projects remember samples by path; when a project moves between machines,
Fader finds each sample again by its folder and file name under the library.

## FLkey Mini

Fader uses the FLkey as a standard MIDI device: keys, pitch and the pads work
straight away. For the knobs and buttons, open **MIDI**, press **Learn** next
to a function, then move the control. The Play button sends MIDI start/stop
and works without setup.

The FLkey's deeper DAW integration (pad lights, the Channel Rack and
Sequencer pad modes) is a private protocol that Novation has not published,
so Fader does not use it.

## Not built yet

- Hosting VST3 / CLAP / LV2 plugins.
- SoundFont (`.sf2`) and WavPack (`.wv`) support.
- Audio recording, automation clips, note velocity editing, time-stretching.

## Layout

| Crate | Purpose |
| --- | --- |
| `fader-core` | Project model, editing operations, sample library lookup |
| `fader-engine` | Realtime engine: sequencer, sampler and synth voices, effects, mixer |
| `fader-midi` | MIDI input and MIDI-learn bindings |
| `fader-app` | The interface (egui) and audio output (cpal) |

```bash
cargo test --workspace
# Decode every sample in a real library and render the starter beat with it:
FADER_LIBRARY=~/Fader/Library cargo test --workspace -- --ignored
```

`fader --screenshot out.png` saves a picture of the window and exits.

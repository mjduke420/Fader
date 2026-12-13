# Fader

A pattern-based digital audio workstation, written in
Rust for Ubuntu (it also builds and runs on Windows). It works with a Novation
FLkey Mini, or any class-compliant MIDI keyboard, out of the box.

![The main window: browser, channel rack, piano roll, playlist, FLkey and channel panels docked together, with the mixer across the bottom](docs/screenshots/main-window.png)

![Live mode: two decks of pattern pads with filter, delay, reverb and volume knobs, and a crossfader between them](docs/screenshots/live-decks.png)

## What it does

- **Channel rack** with a step sequencer: mute, pan, volume, mixer routing, 1 to 8 bars per pattern. Each channel has a colour (click it to change), drag samples in from the browser, and **+** adds a channel. Click and drag across steps to paint them on or off. **Swing** (the knob beside the pattern length) pushes every second 16th late; about 66% is a triplet shuffle. Right-click a step to **roll** it: ×2, ×3, ×4, ×6 or ×8 even hits, with the velocity even, rising or falling (trap hat rolls); a rolled step shows a notch between its hits.
- **Piano roll** per channel, with a **Paint / Select** toggle. Select: drag a box or click notes (Shift adds), drag them to move the group, and **Copy / Cut / Paste / Delete / All** (Ctrl+C, Ctrl+X, Ctrl+V, Delete, Ctrl+A); paste goes in at the orange line, straight after what was copied or wherever you click. Paint: click to add, drag to move, drag the right edge to lengthen or shorten, right-click to delete. Zoom with the − / + buttons or Ctrl + wheel; **Snap** goes down to 1/64 notes, with triplet snaps 1/8T, 1/16T and 1/32T too. **Chop** cuts the selected notes into repeats the snap size long: draw a long hat note, pick 1/32T and chop it for a triplet roll. **Slide** notes (or Shift-click a note) glide the playing note to a new pitch. The lane underneath sets each note's volume or pan.
- **Playlist**: arrange patterns on 12 tracks; **PAT** plays the current pattern and **SONG** the whole playlist. Clips take the colour of the channel they play. Right-click a clip to rename its pattern, split it into one clip per channel, or delete it; right-click a track to name it.
- **Automation**: right-click a knob, fader or mute light and choose **Automate** to put its curve on the playlist. Click to add points, drag them, drag the title to move the clip and its right end to stretch it. Curves play in SONG mode and in exports.
- **Live mode** (the **LIVE** button beside PAT and SONG): two DJ-style decks. Each deck has eight pads holding patterns; a pad plays its whole pattern from the next beat, bar, 2 or 4 bars or phrase (pick under **Launch on**), and both decks can play at once. Each deck has a filter (left low-pass, right high-pass), delay and reverb sends and a volume, and the crossfader blends the two. Right-click a pad to choose its pattern. On the FLkey pads 1–4 and 9–12 (the left half) are deck A and pads 5–8 and 13–16 (the right half) deck B, knobs 1–4 and 5–8 are the deck knobs, and the mod strip is the crossfader. Under the decks is a list of every pattern with its waveform: press **Record** on the FLkey (or **Load**), choose a pattern with the channel rack buttons, then press a pad to load it there. Press a playing pad again to stop its deck at the next launch line. A pad can play its pattern once instead of looping (right-click it, or hold Shift and press it on the FLkey; Shift with pads 1–3 is kept by the FLkey for its own layouts): a one-shot plays through, then the deck goes back to the loop it was playing.
- **Mixer**: master plus 8 inserts, growing to 100 with **+ Add**, each with a **Ducker** (the pumping side-chain sound: pick the kick channel as its trigger and the track dips each time the kick plays, even if the kick is muted on the mixer; with no trigger it dips on every beat; depth, release and shape, with its curve drawn), a look-ahead **Limiter** (gain, ceiling, release; on the master by default in new projects, after the master fader so nothing pushes past the ceiling), the **Forge Amp** guitar amp (presets Clean, Crunch, Lead, Djent and Fuzz bass; noise gate, overdrive pedal, two-stage preamp, bass / mid / treble, presence and a 4x12 cabinet), a bitcrusher (bits, rate, mix), a five-band parametric EQ (drag the coloured handles, scroll to change a band's width; **Pop out** opens it in a bigger, resizable window), a low-pass filter, tempo-synced delay and reverb, and level meters. Any insert can play into another (the **Output** picker) to share its effects.
- **Instruments**: a sampler (WAV, FLAC, OGG, MP3) with tune in semitones and fractions (808s in key), start point, reverse, attack, decay (shortens a long 808 or crash) and release, **cut groups** (channels in one group stop each other, so the closed hat chokes the open hat; the starter kit's hats come set up this way) and **mono** with glide (each note stops the last; overlapping notes slide, for 808 slides), a three-oscillator synth, and a mono **bass synth** (saw or square with a sine sub, a detuned "reese" oscillator, a 24 dB resonant filter with its own envelope, drive, and glide between overlapping notes).
- **Fader Kit**: Fader's own drums and instruments, synthesised from scratch and written to `~/Fader/Library/Fader Kit` on first start: kick, boom, snare, clap, hats, ride, crash, rim, toms, cowbell, shaker, and bass pluck, sub bass, electric piano, pluck, saw lead, warm pad, organ and bell. Delete a file and it comes back; replace one and yours is kept.
- **AI control** over MCP: an assistant can read the project, add channels, program drums and melodies, change any instrument or effect setting, arrange the song and press play, all live in the open window (see below).
- **Browser** over your sample folders with search; click to preview, double-click to add as a channel, right-click > **Edit and chop…** to open a sample in the editor. Its **Plugins** list adds the synth or bass synth to the rack, or puts the Forge Amp (pick a preset), bitcrusher, delay, reverb, EQ or low-pass on the mixer track selected in the mixer.
- **Recording**: **● Mic** records the default audio input (time and level show beside it). Stopping saves `Take NNN.wav` to `~/Fader/Library/Recordings` and opens it in the sample editor.
- **Sample editor**: waveform; drag to select, play all or the selection, trim to sound; split evenly or **Auto-chop** where each word or hit starts; **Save … → rack** writes each piece (faded, optionally normalised) to `Recordings/Chops/<name>/` and adds it as a channel, ready for the step sequencer, piano roll and FLkey pads. The original take is never changed.
- **MIDI**: keys play the selected channel, the pitch and modulation wheels bend and add vibrato to played notes, pads work in three modes, knobs set mixer volumes, MIDI learn for knobs and buttons, and recording: **Rec** plays the pattern and puts pad hits and keys on the nearest step.
- Save / open `.fader` projects (JSON), undo / redo, export to WAV or FLAC.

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

To add Fader to the app grid and pin it to the dock (GNOME):

```bash
./tools/install-desktop.sh
```

File dialogs use the desktop portal (`xdg-desktop-portal`), which Ubuntu
desktop has by default. To let Fader use the audio device without `sudo`,
your user should be in the `audio` group if you use plain ALSA; PipeWire
needs nothing extra.

## Samples

Fader looks for samples in `~/Fader/Library`, where it writes its own Fader
Kit on first start. Add other folders with **File > Add sample folder**.

Projects remember samples by path; when a project moves between machines,
Fader finds each sample again by its folder and file name under the library.

## FLkey Mini

Keys, the pitch strip and the modulation strip work straight away. The
modulation strip adds vibrato; the pitch strip bends up to two semitones.

**Pads.** Hold Shift and press one of the first three pads (top row, from the
left) to pick what the pads do. The FLkey switches its own pad layout and
tells Fader, which follows. The toolbar's **Pads** buttons do the same and
switch the FLkey with them.

| Shift + pad | Mode | The pads then |
| --- | --- | --- |
| 1 | Channel rack | each play one rack channel, top-left first |
| 2 | Instrument | play notes on the selected channel, low notes on the bottom row |
| 3 | Sequencer | switch steps 1 to 16 of the selected channel on and off |

**Knobs.** Knobs 1 to 8 set the volume of mixer inserts 1 to 8. To use a knob
for something else, open **MIDI**, press **Learn** next to a function and move
the knob; learned controls win over the defaults.

**Buttons.** Play and Record drive the transport, and the Channel Rack up and
down buttons move the selected channel.

Shift and the buttons need the FLkey's DAW mode, which Fader switches on over
the keyboard's second MIDI port when it starts (untick it in the **MIDI**
window to leave the keyboard alone). Novation has not published the FLkey's
messages, so Fader uses the ones from their published Launchkey guides, which
the FLkey answers to. The MIDI window shows the last messages received, and
`fader --midi-log file.txt` writes them all to a file, to check what a control
sends. To watch a controller live, run `tools/midi-capture.sh FLkey` (or any
part of its name) and press its controls.

**Pad lights.** The pads light to match the mode: in channel rack mode each
pad shows its channel's colour, in instrument mode they are blue, and in
sequencer mode the selected channel's steps show in its colour with the
playhead in white. A pad turns white while held. The light messages are also
taken from the Launchkey guides.

## Render from the command line

`fader-render` renders a saved project's whole song (SONG mode) to WAV or FLAC
without opening the window, with the same engine as **Export**. Samples are
found the way the app finds them, under `~/Fader/Library` if their stored path
has moved. `--defaults` prints a new project and each kind of channel as JSON,
a starting point for tools that write `.fader` files.

```bash
cargo build --release -p fader-engine --bin fader-render
target/release/fader-render song.fader song.wav
```

## AI control (MCP)

`fader-mcp` is a Model Context Protocol server. While Fader is open, an AI
assistant can use it to build beats and tweak settings, and every change shows
in the window and can be undone with Ctrl+Z.

```bash
cargo build --release -p fader-mcp
```

Claude Code picks it up from `.mcp.json` when started in this folder. For other
assistants (Hermes, Claude Desktop) add a stdio server whose command is the
full path to `target/release/fader-mcp`.

Tools: `get_project`, `list_sounds`, `set_tempo`, `add_channel`,
`remove_channel`, `set_steps`, `set_notes`, `update_channel`,
`update_mixer_track`, `add_pattern`, `set_pattern_bars`, `set_swing`,
`arrange`, `play`, `stop`. Settings are changed with partial objects in the shape `get_project`
returns, so every knob, including the amp and bass synth, is reachable.

Fader listens on 127.0.0.1 only, on a port the system picks, and answers only
requests that carry the random token it writes to
`~/.config/fader/control.json` (readable by you alone). The file is removed
when Fader closes.

## Not built yet

- Live audio monitoring, to hear a guitar through the Forge Amp while playing (record it with ● Mic, then put the take through the amp).

- Hosting VST3 / CLAP / LV2 plugins.
- SoundFont (`.sf2`) and WavPack (`.wv`) support.
- Audio recording, automation of effects, note velocity editing, time-stretching.

## Layout

| Crate | Purpose |
| --- | --- |
| `fader-core` | Project model, editing operations, sample library lookup |
| `fader-engine` | Realtime engine: sequencer, sampler and synth voices, effects, mixer |
| `fader-midi` | MIDI input and MIDI-learn bindings |
| `fader-control` | Remote-control protocol, project edits, the local control port and its client |
| `fader-mcp` | The MCP server for AI assistants |
| `fader-app` | The interface (egui) and audio output (cpal) |

```bash
cargo test --workspace
# Decode every sample in a real library and render the starter beat with it:
FADER_LIBRARY=~/Fader/Library cargo test --workspace -- --ignored
```

`fader --screenshot out.png` saves a picture of the window and exits.

# Fader

A pattern-based digital audio workstation, written in
Rust for Ubuntu (it also builds and runs on Windows). It works with a Novation
FLkey Mini, or any class-compliant MIDI keyboard, out of the box.

![Write: the patterns on the left, the channel rack over the piano roll on one ruler, a held key lit, and the channel's settings on the right](docs/screenshots/main-window.png)

![Live mode: a pattern playing on deck A, with the next one waiting on deck B and a crossfader between them](docs/screenshots/live-decks.png)

## What it does

The window has five workspaces, picked along the top; Fader opens in the one you left.

- **Write**: the channel rack over the piano roll, on one ruler so steps and notes line up, with the channel's settings beside them.
- **Arrange**: the playlist.
- **Mix**: a strip for each mixer track in use, and the selected one's EQ and effects.
- **Record**: voice or guitar, with the take drawn as it is recorded, and the Katana panel.
- **Live**: two decks.

**Pattern**, **Song** and **Decks** beside the tempo choose what plays. Changing workspace while the music plays does not change what you hear.

- **Channel rack** with a step sequencer: mute, pan, volume, mixer routing, 1 to 8 bars per pattern. Each channel has a colour (click it to change), drag samples in from the browser, and **Add channel** adds one. A channel with a melody shows its notes instead of steps. Click and drag across steps to paint them on or off. **Swing** (the knob beside the pattern length) pushes every second 16th late; about 66% is a triplet shuffle. Right-click a step to **roll** it: ×2, ×3, ×4, ×6 or ×8 even hits, with the velocity even, rising or falling (trap hat rolls); a rolled step shows a notch between its hits.
- **Piano roll** per channel (click a channel to see its notes). Keys held on the MIDI or typing keyboard light up, with their rows. It has a **Paint / Select** toggle. Select: drag a box or click notes (Shift adds), drag them to move the group, and **Copy / Cut / Paste / Delete / All** (Ctrl+C, Ctrl+X, Ctrl+V, Delete, Ctrl+A); paste goes in at the orange line, straight after what was copied or wherever you click. Paint: click to add, drag to move, drag the right edge to lengthen or shorten, right-click to delete. With either tool, hold **Ctrl** and drag across notes to delete them. Zoom with the − / + buttons or Ctrl + wheel; **Snap** goes down to 1/64 notes, with triplet snaps 1/8T, 1/16T and 1/32T too. **Chop** cuts the selected notes into repeats the snap size long: draw a long hat note, pick 1/32T and chop it for a triplet roll. **Slide** notes (or Shift-click a note) glide the playing note to a new pitch. The lane underneath sets each note's volume or pan.
- **Key and chords**: beside the piano roll, pick the song's **Key** and scale; its notes are the light rows. **Lock** keeps notes you paint, move or play live in the key, on the FLkey, the typing keyboard and the vocoder (it is in **Record** too), and they are recorded as you hear them; drums, pads and sliced breaks are left alone, and **Fit notes** moves the ones already there into it. **Chord** paints a whole chord with each click: **In key** always fits the song, or choose major, minor, 7ths, sus, diminished or power chords.
- **Arpeggiator**: tick it at the top of the channel's settings, on any instrument. Chords in patterns and keys you hold play as a run, in time: up, down, up and down or random, over 1 to 4 octaves, from 1/4 to 1/32 triplets. The chords stay as written.
- **Templates**: **File > New from template** starts a drum and bass, house and EDM, trap or dubstep song, with drums, bass, chords, a riser into a drop and the ducking set up. **Add > Drum kit** adds just a genre's drums to the song you have.
- **Playlist**: arrange patterns on 12 tracks; **Pattern** plays the current pattern and **Song** the whole playlist. Click or drag across empty bars to paint the current pattern; hold **Ctrl** and drag across clips to delete them, recordings and automation included. Clips take the colour of the channel they play. Right-click a clip to rename its pattern, split it into one clip per channel, or delete it; right-click a track to name it.
- **Recordings on the playlist**: drag a sample from the browser onto a playlist track (or right-click it > **Add to the playlist**). Drag it to move it, drag either end to trim it; it snaps to beats unless you hold Alt. Right-click it to split it, tune it, set its volume or mixer track, or tick **Follow tempo**, which stretches it to the song without changing its pitch. **Fit to** 1, 2, 4, 8 or 16 bars sets that up for a loop. They play in Song mode and in exports. Sampler channels have **Follow tempo** too.
- **Break slicer**: right-click a drum loop in the browser, or a recording on the playlist, and choose **Slice break to a pattern** (**Slice to a pattern** on the playlist). Fader cuts it at its hits, puts a slice on each key from C5 up, and makes a pattern that plays them in order; move the notes to rearrange the break. To set the cuts yourself, use **Slices to one channel** in the sample editor.
- **Automation**: right-click almost any knob, slider, fader or switch, on a channel, an instrument or an effect, and choose **Automate** to put its curve on the playlist. Click to add points, drag them, drag the title to move the clip and its right end to stretch it. Curves play in Song mode and in exports.
- **Live**: two DJ-style decks. Each deck has eight pads holding patterns; a pad plays its whole pattern from the next beat, bar, 2 or 4 bars or phrase (pick under **Launch on**), and both decks can play at once. Each deck has a filter (left low-pass, right high-pass), delay and reverb sends and a volume, and the crossfader blends the two. Right-click a pad to choose its pattern. On the FLkey pads 1–4 and 9–12 (the left half) are deck A and pads 5–8 and 13–16 (the right half) deck B, knobs 1–4 and 5–8 are the deck knobs, and the mod strip is the crossfader. To load pads, press **Record** on the FLkey (or **Load pads**) for the list of patterns, choose a pattern with the channel rack buttons, then press a pad to load it there. Press a playing pad again to stop its deck at the next launch line. A pad can play its pattern once instead of looping (right-click it, or hold Shift and press it on the FLkey; Shift with pads 1–3 is kept by the FLkey for its own layouts): a one-shot plays through, then the deck goes back to the loop it was playing.
- **Mixer**: master plus 8 inserts, growing to 100; the ones in use have a strip, and **+** brings out another. Each has a **Ducker** (the pumping side-chain sound: pick the kick channel as its trigger and the track dips each time the kick plays, even if the kick is muted on the mixer; with no trigger it dips on every beat; depth, release and shape, with its curve drawn), a look-ahead **Limiter** (gain, ceiling, release; on the master by default in new projects, after the master fader so nothing pushes past the ceiling), the **Forge Amp** guitar amp (presets Clean, Crunch, Lead, Djent and Fuzz bass; noise gate, overdrive pedal, two-stage preamp, bass / mid / treble, presence and a 4x12 cabinet), a bitcrusher (bits, rate, mix), a **saturator** (warm, hard or folding), **OTT** (loud parts pushed down and quiet ones pulled up in three bands, for dense, bright EDM sounds), a five-band parametric EQ, always in sight (drag the coloured handles, scroll to change a band's width), a filter (low-pass, high-pass, band-pass or notch), tempo-synced delay and reverb, and level meters. Any insert can play into another (**plays into**, or the button under its strip) to share its effects.
- **Instruments**: a sampler (WAV, FLAC, OGG, MP3) with tune in semitones and fractions (808s in key), start point, reverse, attack, decay (shortens a long 808 or crash) and release, **cut groups** (channels in one group stop each other, so the closed hat chokes the open hat; the starter kit's hats come set up this way) and **mono** with glide (each note stops the last; overlapping notes slide, for 808 slides), a three-oscillator synth, and a mono **bass synth** (saw or square with a sine sub, a detuned "reese" oscillator, a 24 dB resonant filter with its own envelope, drive, and glide between overlapping notes). Both synths have ready-made sounds under **Sound**, among them **808**, **Reese**, **Wobble** and **Supersaw**.
- **Movement**: the synth, bass synth and sampler each have two **LFOs**, which move the cutoff, pitch, volume or pan in time with the song (or freely), and a **pitch envelope** that drops each note onto its pitch, for the punch of an 808. The synths also have **unison** (up to 7 detuned voices spread across the stereo field) and a choice of low-pass, high-pass, band-pass or notch filter. Automate an LFO's speed for a wobble that changes.
- **Fader Kit**: Fader's own drums and instruments, synthesised from scratch and written to `~/Fader/Library/Fader Kit` on first start: kick, boom, snare, clap, hats, ride, crash, rim, toms, cowbell, shaker, a punch kick, break and trap snares, build-up sounds (two risers, a downlifter, an impact and a sub drop, in `Effects`; the risers and downlifter last two bars at any tempo), and bass pluck, sub bass, electric piano, pluck, saw lead, warm pad, organ and bell. Delete a file and it comes back; replace one and yours is kept.
- **AI control** over MCP: an assistant can read the project, add channels, program drums and melodies, change any instrument or effect setting, arrange the song and press play, all live in the open window (see below).
- **Browser** over your sample folders with search; click to preview, double-click to add as a channel, right-click > **Edit and chop…** to open a sample in the editor. Its **Instruments and effects** list adds the synth or bass synth to the rack, or puts the Forge Amp (pick a preset), bitcrusher, saturator, OTT, delay, reverb, EQ or low-pass on the mixer track selected in the mixer.
- **Microphone test** (**Test the mic**, in Record): a large level meter that says in words whether you are too quiet, too loud or not heard at all, and a list to pick another input than the system's default. Voice and samples both use the one picked.
- **Recording a sample**: **Record a sample**, in Record, records the chosen audio input (time and level show beside it). Stopping saves `Take NNN.wav` to `~/Fader/Library/Recordings` and opens it in the sample editor.
- **Plugins**: plays CLAP instruments, the open plugin format, such as the free synth Surge XT. Put them in `~/.clap` and they appear under **Installed plugins** in the browser's Instruments and effects; click one to add it as a channel. The channel's settings have its ready-made sounds (search, pick a kind, or step with ◀ ▶) and all its controls. Its settings are saved in the project and covered by undo, and it plays in exports and live mode. A project only names its plugins, so one from someone else never runs anything you have not installed. Slide notes do not bend a plugin, and in live mode all of a plugin's notes go through the deck that played it last. A plugin runs inside Fader, so one that crashes takes Fader with it.
- **Singing along** (**Voice** in Record, or **Pitch corrector** and **Vocoder** in the browser): sing into the microphone over the pattern, song or decks and hear yourself through Fader. **Pitch correction** pulls your voice onto the nearest note of a key and scale, gently or hard (**Speed** at 100% is the robotic effect). **Vocoder** turns the voice into a synth chord: hold keys on the FLkey (or the computer keyboard) and sing, and the keys set the notes while your voice makes the words; the pads keep launching patterns. **Record voice** records 1, 2, 4 or 8 bars of the finished sound in time with the music (from the top of the pattern, the next bar of the song, or live mode's launch line) and makes it a new pattern: on a free pad in live mode, on the playlist at the bar you sang it in Song mode. Wear headphones, or the microphone hears the speakers. If takes land early or late, move **Timing**. A recorded vocal follows the tempo if you change it later.
- **Playing guitar along** (**Guitar** in Record): plug in an amp that has USB audio and press it. A Boss Katana is found by itself, by its finished sound (**Processed Signal**); any other input can be picked beside **Input**, such as the Katana's dry **DI Capture**, and is remembered apart from the microphone. **Record guitar** works like **Record voice**, but in stereo and exactly as the amp sends it, with no pitch correction or gate. **Hear it through Fader** is off to begin with, as you hear the amp itself. Voice and Guitar take turns: opening one closes the other.
- **Amp panel** (a Boss Katana MkII, in Record with the guitar on): the amp's own top panel, read from the amp over USB, so it follows the knobs, buttons and foot pedal as well as the mouse. Drag a knob or use the wheel; the double knobs turn the inner effect in the middle and the outer one on the ring. Click an effect's button for its next colour, right-click it to pick one by name. The row above plays the eight stored presets; **Save** and **Save to…** store the sound on the amp, after copying the preset they replace to `~/Fader/Katana backups`, and **Undo save** puts it back. Changes made on PANEL are kept by the amp itself. Master and power control only work on the amp.
- **Sample editor**: waveform; drag to select, play all or the selection, trim to sound; split evenly or **Auto-chop** where each word or hit starts; **Save … to rack** writes each piece (faded, optionally normalised) to `Recordings/Chops/<name>/` and adds it as a channel, ready for the step sequencer, piano roll and FLkey pads. The original take is never changed.
- **Editing a recording in its pattern**: right-click a pattern (its clip on the playlist, its pad or row in live mode, or the pattern list) or its channel in the rack, and choose **Edit audio (trim, chop)…**. **Trim pattern to selection** keeps only the part you drag across, and **Chop pattern into slices** gives each slice a channel of its own in the pattern. Everything stays in time with the music unless **Move to the start** is ticked. Undo brings the old version back.
- **MIDI**: keys play the selected channel, the pitch and modulation wheels bend and add vibrato to played notes, pads work in three modes, knobs set mixer volumes, MIDI learn for knobs and buttons, and recording: **Keys** plays the pattern and puts pad hits and keys on the nearest step.
- Save / open `.fader` projects (JSON), undo / redo, export to WAV or FLAC.

## A closer look

Singing over the song in Record, with a four-bar take being recorded into a
new pattern:

![Record with the voice on: the input and take settings on the left, the take filling in over the song, and the pitch corrector and vocoder below](docs/screenshots/voice.png)

Surge XT playing a channel, with its sounds searched for "warm" and its
controls beside them:

![The Channel panel showing the Surge XT plugin: a searchable list of its sounds with one picked, and sliders for its controls](docs/screenshots/plugins.png)

Chopping a recorded vocal where it sits in the song, after **Auto-chop** has
found the words:

![The sample editor over the playlist, with a vocal's waveform cut into slices at the start of each word](docs/screenshots/edit-recording.png)

## Keys

| Key | Action |
| --- | --- |
| Space | Play / stop |
| L | Switch pattern / song mode |
| F5, F6, F9, F10, F11 | Arrange, Write, Mix, Record, Live |
| F8 | Show or hide the sounds |
| Z S X D C … and Q 2 W 3 E … | Play notes on the selected channel |
| Ctrl+Z, Ctrl+Y | Undo, redo |
| Ctrl + left drag | Delete the notes or playlist clips you drag across |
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

`fader-render` renders a saved project's whole song (Song mode) to WAV or FLAC
without opening the window, with the same engine as **Export**. Samples are
found the way the app finds them, under `~/Fader/Library` if their stored path
has moved. `--defaults` prints a new project and each kind of channel as JSON,
a starting point for tools that write `.fader` files. It cannot render channels
played by plugins; export those from the app.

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

See the [roadmap](docs/ROADMAP.md). Next up: a sample player for free
piano and orchestra libraries.

## Layout

| Crate | Purpose |
| --- | --- |
| `fader-core` | Project model, editing operations, sample library lookup |
| `fader-engine` | Realtime engine: sequencer, sampler and synth voices, effects, mixer |
| `fader-plugin` | Finds and runs CLAP plugins |
| `fader-midi` | MIDI input and MIDI-learn bindings |
| `fader-control` | Remote-control protocol, project edits, the local control port and its client |
| `fader-mcp` | The MCP server for AI assistants |
| `fader-app` | The interface (egui) and audio output (cpal) |

```bash
cargo test --workspace
# Try the plugin host on a real plugin (Surge XT with its sounds)
FADER_TEST_CLAP="$HOME/.clap/Surge XT.clap" cargo test -p fader-plugin -- --ignored
# Decode every sample in a real library and render the starter beat with it:
FADER_LIBRARY=~/Fader/Library cargo test --workspace -- --ignored
```

`fader --screenshot out.png` saves a picture of the window and exits; add
`--workspace write` (or `arrange`, `mix`, `record`, `live`) for a workspace,
`--voice` or `--guitar` for Record with that on, and `--mic-test` for the
microphone test.

To check that recorded vocals land on the beat, loop the output back to the
input (a cable or a virtual device) and run
`cargo test -p fader-app -- --ignored loopback --nocapture`.

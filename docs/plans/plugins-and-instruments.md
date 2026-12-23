# Fader: getting the sounds of the big plugins

Checked on 2026-12-23. "Unverified" means I could not confirm it from a primary source.

## 1. The short answer

- None of the commercial names on the list ship a public native Linux build. Serum 2 has a
  Linux beta for owners, but it sits behind a login on Xfer's forum.
- They all run, more or less, through Wine + yabridge. That needs Wine Staging 9.21 exactly (or a
  yabridge dev build), a Windows installer, a vendor login, and VST3 hosting in Fader. It breaks easily.
- Free native plugins cover most of the same ground: Surge XT, Vital/Vitalium, Odin 2, Dexed,
  Decent Sampler, sfizz. Fader can host them once it speaks CLAP.
- **The spike works.** Fader-style Rust code (clack-host 0.2.0) loaded Surge XT 1.4.0 (CLAP),
  played a chord and a melody, rendered 6 s offline to WAV, and saved and restored the plugin state.
  The output is loud and the notes are at the right pitches (section 5).
- For Fader's own instruments: an SFZ multisampler gets the most sound for the work (free orchestra,
  piano and drum libraries). After that, an original wavetable synth and a deeper drum kit.

## 2. The list

| Item | Linux native? | Formats, price, licence | Login / installer | Verdict for Fader |
| --- | --- | --- | --- | --- |
| Serum 2 (Xfer) | No public build. Product page: Windows, macOS only [1]. A Serum 2 Linux beta exists for owners: a forum page that needs a login, confirmed by Xfer's reply in an Oct 2026 thread [2]. Formats of the beta: unverified. | VST3, AU, AAX. $249, or $9.99/mo Rent-to-Own through Splice [1][3]. Proprietary, not redistributable. | Xfer account, limited machines. Splice RTO does not work on Linux [2]. | **Wine (fragile), or the beta if the user owns Serum 2.** The beta would need VST3 or CLAP hosting (unverified which). **Build our own:** wavetable synth (slice B). Free now: Vital, Surge XT. |
| Serum 1 | No. Xfer: "not going to support Linux natively ever on the current codebase" [4]. | VST2/VST3/AU/AAX, proprietary. | Xfer account. | Wine: yabridge README says disable `d2d1.dll`, install `gdiplus` [5]. Serum 2 under yabridge has GUI glitches (yabridge issue #413) [6]. |
| Omnisphere 3 (Spectrasonics) | No. Mac/Windows only [7]. | VST3, VST2, AU, AAX. Price: unverified on the vendor page (dealers list about $499). 64 GB library. Proprietary. | Spectrasonics account download, no demo [7]. | **Not practical** (huge proprietary library, no yabridge notes found). **Build our own:** pads and textures come from the wavetable synth plus the multisampler. |
| Pigments 6 (Arturia) | No. Windows 10+, macOS 11+ [8]. | VST, AAX, AU, NKS, standalone (no CLAP listed). $199 [8]. Proprietary. | Arturia Software Center. | **Wine (fragile):** yabridge notes JUCE tooltip GUI freezes in Arturia plugins [5]. **Build our own:** wavetable synth. Free now: Surge XT. |
| Vital (Matt Tytel) | **Yes.** Ubuntu 18.04+, 64-bit, OpenGL 3 [9]. | Free Basic tier, Plus $25, Pro $80, or $5/mo [9][10]. Linux formats: KVR lists VST, VST3, CLAP, LV2 [10]; which of those the Linux build has is unverified. Source GPLv3, but the name "Vital" is a trademark and builds must not use it [11]. | Download goes through a Vital account (vendor site has Account/sign-in; not tested, no account made). | **Host it.** Fader cannot redistribute "Vital". **Vitalium** is the free fork in DISTRHO-Ports (`ports-juce6.0/vitalium`) [12], GPLv3, no account. Its formats (LV2/VST3, CLAP?) unverified. |
| Spitfire LABS | No. Spitfire: "not designed, built or tested to be run on Linux" (Aug 2026) [13]. | LABS packs are now free inside Splice INSTRUMENT [14]. Proprietary. | Free Splice account needed [14]. Splice desktop does not run on Linux [2]. | **Not practical** now that it lives in Splice. **Build our own:** multisampler + free libraries. |
| BBC Symphony Orchestra Discover | No [13]. | Free ($0), AU, VST3, AAX (search snippet of the Spitfire pages; the product page blocked my fetch) [15]. Proprietary. | Spitfire account and app. | **Wine (fragile):** yabridge says if BBC SO / LABS fail to load samples, reinstall into a clean prefix [5]. **Build our own:** multisampler + VSCO 2 CE, Sonatina (SSO). |
| Kontakt 8 / Kontakt Player | No. Windows/macOS (search snippets of NI pages; the NI page blocked my fetch) [16]. | VST3, AU, AAX. Player free, full Kontakt paid (price unverified). Library formats are proprietary and often encrypted. | Native Access 2. yabridge: NI plugins work, but current Native Access "needs some extra work" under Wine [5]. | **Not practical** as a target. **Build our own:** SFZ multisampler covers "load a multisampled instrument". |
| Keyscape | No. Mac/Windows, 80 GB (30 GB lite) [17]. | VST3, VST2, AU, AAX. Price unverified (dealers about $379 to $399). | Spectrasonics account. | **Not practical. Build our own:** piano via multisampler + Salamander Grand Piano (CC-BY 3.0); electric piano from Fader Kit. |
| Addictive Drums 2 (XLN) | No. | VST, AU, AAX, standalone. $169, on sale $109 [18]. Proprietary. | XLN installer, internet during install (search snippet of XLN page) [18]. | **Not practical. Build our own:** drum kit v2 (slice C). |
| Xpand!2 (AIR) | No. Windows 10/11, macOS 13 to 15 [19]. | VST/AU/AAX (VST3 added in 2024 update) [19]. Price unverified. | Internet needed to authorise [19]. | **Not practical. Build our own:** a "many sounds in one" pack: multisampler presets + wavetable presets. |
| ZENOLOGY (Roland) | No. "plug-in for Mac and Windows", Windows 11, virtual machines not supported [20]. | VST3.7, AU, AAX. Lite free with a Roland Account; Pro paid [20]. | Roland Account, internet to authenticate [20]. | **Not practical. Build our own:** same as Xpand!2. |

### Wine + yabridge, the practical state

- yabridge 5.1.1 (Nov 2024) is the latest release; repo still active (pushed Nov 2026) [21].
- README: tested with Wine Staging 9.21. "Wine 9.22 and Wine 10.x currently don't work with yabridge
  5.1.1": downgrade to 9.21 or use a dev build [5]. Ubuntu users need Wine Staging from WineHQ.
- It bridges Windows VST2, VST3 and CLAP. Serum 2, Omnisphere, Pigments, Kontakt and Spitfire are
  VST3 (no CLAP), so **Fader would need VST3 hosting** to use any of them, not only CLAP.
- Each needs a vendor installer and login inside Wine. I installed nothing and made no accounts, so
  none of this is tested here.

### Free and open alternatives that run natively

| Project | Latest | Licence | Linux formats | Covers |
| --- | --- | --- | --- | --- |
| Surge XT | 1.4.0, 2026-12-21 [22] | GPL-3.0 | CLAP, VST3, LV2, standalone, CLI (all in the tarball, checked) | Serum/Pigments-class hybrid synth, wavetables, FX. **Spike tested.** |
| Vitalium | DISTRHO-Ports [12] | GPL-3.0 | LV2/VST3 (CLAP unverified) | Vital without the name or account |
| Odin 2 | 2.4.2, 2026-12-15 [23] | GPL-3.0 (font OFL) | VST3, CLAP, LV2; Linux .deb and .zip | Analog-style poly synth |
| Dexed | 1.1.1, 2026-11-27 [24] | GPL-3.0 (msfa part Apache-2.0) | VST3, CLAP. Linux binary on the release page: unverified (source tarball only seen) | DX7 FM: electric pianos, bells (Xpand!/Zenology ground) |
| sfizz | 1.2.3 [25] | BSD-2-Clause | LV2, VST3 (sfizz-ui) | SFZ player, Kontakt-like for free libraries |
| Decent Sampler | 1.49.0 [26] | Free, closed source, EULA (redistribution terms unverified) | VST, VST3, CLAP, standalone (x64 and ARM64) | Free sample instruments (.dspreset) |
| Geonkick | 3.9.3, 2026-12-22 | GPL-3.0 | Linux binaries | Synthesised drums |
| Cardinal | 26.02 | GPL-3.0 | Linux builds | Modular |

Free sample libraries:

| Library | Licence (exact) | Note |
| --- | --- | --- |
| VSCO 2 Community Edition | CC0-1.0 (GitHub licence field) [27] | Orchestra, SFZ. Safe to bundle. |
| Sonatina Symphonic Orchestra (SSO 4.0, peastman) | Creative Commons Sampling Plus 1.0 [28] | Orchestra, SFZ. Sampling Plus: no use in advertising; whole-work copying only non-commercially. Fine to offer as a download; think before bundling. |
| Salamander Grand Piano (sfzinstruments) | CC-BY 3.0 [29] | Piano, SFZ. Must credit the author in the UI. |

Do not copy Surge, Vital, Dexed or Odin code into Fader: they are GPL and Fader is MIT. Hosting
them as separate plugin files the user downloads is fine. Do not bundle their binaries inside
Fader's own downloads without a GPL-compliant bundle (source offer); the simple path is "download on
request from the official release".

## 3. Rust hosting options

| | CLAP | VST3 | LV2 |
| --- | --- | --- | --- |
| Crate | `clack-host` 0.2.0 + `clack-extensions` 0.2.0 (2026-09-12) [30]; `clap-sys` 0.6.0 for raw FFI | `vst3` 0.3.0 (coupler-rs, 2025-12-07) [31] | `livi` 0.9.0 (2026-10-25) [32] over C `lilv` |
| Licence | clack MIT OR Apache-2.0; CLAP itself MIT [33] | crate MIT OR Apache-2.0. **Steinberg VST3 SDK is now MIT**: LICENSE.txt is the MIT text, and the README says GPLv3 and the proprietary licence "is no longer available" [34] | livi MIT; lilv ISC [35] |
| Effect on Fader (MIT) | None. Compatible. | None now that the SDK is MIT. | None. Needs `liblilv-dev` (headers missing on this PC: runtime `.so.0.26.2` only), a `sudo apt` step. |
| Edition | clack-host is edition 2024, rust 1.85+. Fine as a dependency of an edition 2021 crate (spike built with cargo 1.100.1). | | |
| Realtime | Good. Audio processor is `Send`, instance stays on main thread; `EventBuffer::with_capacity` and `AudioPorts::with_capacity` allocate up front. The plugin's own code may still allocate: out of our control. | COM-style calls, `IComponent` + `IEditController` split, more to get right. | Fine; URID map and worker extension need care. |
| State | `state` extension: spike saved 58,663 bytes, loaded it back, saved again identical. | `IComponent::getState` + controller state (two blobs). | State extension via livi/lilv. |
| GUI on Linux | Plugin picks the API. Surge XT 1.4.0 answered: x11 embedded **yes**, x11 floating no, wayland no. JUCE-based CLAP plugins also need the host's `timer-support` and `posix-fd-support` extensions to run their GUI loop. | X11 embedding via `IPlugView` + host `IRunLoop` (fd and timer callbacks). | X11 via suil or plugin-provided UI. |
| Who has it | Surge XT, Odin 2, Dexed, Decent Sampler, (Vital per KVR) | Nearly all, and every yabridge-bridged Windows plugin on the list | Surge XT, Odin 2, Vitalium, sfizz |

**Windows on Wayland.** Fader's eframe window is a native Wayland surface, so it cannot be the X11
parent a plugin embeds into. Plan: open one plain X11 top-level window per plugin editor (through
XWayland, which is present at `/usr/bin/Xwayland`), with `x11rb` or a winit window forced onto the
X11 backend, and embed the plugin there. It floats beside Fader, not docked inside it. GNOME
places XWayland windows by itself, so "keep on top" and positioning are best effort. Not tested in
the spike: no window was opened. Alternative: run all of Fader under X11 (`WINIT_UNIX_BACKEND=x11`)
so it can embed, at the cost of Wayland scaling.

**Recommendation:** CLAP first with clack (cleanest API, all the free targets have it, already
proven here). VST3 second, only when the user wants Wine-bridged Windows plugins or a VST3-only native
plugin. LV2 last or never.

## 4. Recommended order of work

1. **A. CLAP hosting, no GUI** (slices A1 to A5). Unlocks Surge XT, Odin 2, Dexed, Decent Sampler at once.
2. **D. SFZ multisampler** (D1 to D5). Orchestra, piano, any SFZ library, and the base for drums.
3. **A6. Plugin editor windows** (X11 via XWayland), then A7 generic parameter panel and automation.
4. **B. Fader's own wavetable synth.**
5. **C. Drum kit v2** on the multisampler.
6. **A8. VST3 hosting**, only if the user wants Wine/yabridge plugins or the Serum 2 beta.
7. LV2: skip unless a must-have plugin is LV2-only.

Every slice ends with the rust-work checks: `cargo fmt --all --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace`, and a `fader-render` before and after.

### A. Plugin hosting (CLAP)

New crate `crates/fader-plugins` keeps the `unsafe` FFI out of the engine.

- **A1 Scan.** Files: `crates/fader-plugins/src/{lib.rs,scan.rs}`, `Cargo.toml` (add `clack-host`,
  `clack-extensions`). Search `$CLAP_PATH`, `~/.clap`, `/usr/lib/clap`, plus a Fader folder
  `~/Fader/Plugins`. Scan in a child process (`fader-plugins --scan`) so a crashing plugin cannot
  kill Fader; cache results as JSON.
  Accept: unit test scans a temp folder; the Surge XT tarball unpacked there lists
  `org.surge-synth-team.surge-xt` and `...surge-xt-fx` (ignored test, needs the download).
- **A2 Model.** `crates/fader-core/src/model.rs`: `Instrument::Plugin(PluginParams { format, path,
  plugin_id, name, state: String /* base64 */ })`. Serde defaults; old `.fader` files still open
  (test). `fader-control` describe/edit and `fader-mcp` learn about it.
  Accept: round-trip test; `fader-render --defaults` prints it.
- **A3 Engine.** `crates/fader-engine/src/engine.rs`, new `engine/plugin.rs`: a `PluginSlot` holding
  the started processor, pre-sized event buffer and port buffers (`BLOCK` = 64 frames). Arrives by
  `Command::AddPlugin(Box<PluginSlot>)` like `AddFx`, leaves by `Garbage::Plugin`. `engine/trigger.rs`:
  for plugin channels write note-on/off events with frame offsets instead of starting a `Voice`.
  `render_voices` then calls `process` per slot and adds into `bus[track]`. Live keys, pitch bend
  (CLAP note expression or MIDI event) and mod wheel go the same way.
  Accept: test with a tiny in-repo CLAP test plugin built with `clack-plugin` (sine, no GUI) so CI
  does not need Surge: note on gives the right pitch, note off releases, no allocation in
  `process` (counting global allocator in the test). Ignored test with Surge XT.
- **A4 App.** `crates/fader-app/src/plugins.rs` (list scanned plugins under Instruments),
  `app.rs` (owns `PluginInstance`s on the UI thread, services `request_callback` from the egui
  loop, saves state into the model on project save), `audio.rs`. Host handlers use atomics only.
  Accept: add Surge XT from the browser, play keys, save, reopen, sound is the same.
- **A5 Offline render.** `crates/fader-engine/src/bin/fader-render.rs` builds its own instances
  from the saved state. Accept: render a song with a Surge channel twice, RMS within 1 dB (Surge has
  random phase, so not bit-exact; the spike saw peaks of 0.88 and 1.06 for the same notes).
- **A6 Editor windows.** `crates/fader-plugins/src/gui.rs`: X11 window through XWayland, embed,
  implement host `gui`, `timer-support`, `posix-fd-support`; resize. Accept (manual, the user looks):
  Surge XT editor opens, knob turns change the sound, closing does not crash.
- **A7 Parameters.** `params` extension: generic slider panel when there is no GUI, and automation
  targets in `fader-core/src/automation.rs`. Accept: automate Surge cutoff, render shows it.
- **A8 VST3.** `vst3` crate behind the same `PluginSlot` interface. Needed for yabridge plugins.

Risks: a plugin crash takes Fader down (in-process); a later out-of-process host would fix it at a
latency cost. Plugins may allocate or lock in their own `process`. JUCE GUIs without fd/timer
support freeze. Surge from the plugins-only tarball has no factory presets: it plays its built-in
init saw (that is what the spike heard); the `.deb` or portable content adds presets.

### B. Fader's own wavetable synth (original)

Working name to be chosen by the user (not "Serum", "Vital", "Pigments" or anything close). Wavetables
made by Fader's own code, presets written by us, its own look in Fader's theme.

- **B1 Tables.** `crates/fader-engine/src/wavetable/tables.rs`: 2048-sample frames, 64 frames per
  table, built in code (harmonic sweeps, formant vowels, pulse-width sweep, sync sweep, additive
  bells, noise-shaped). Band-limited mip levels per octave, built off the audio thread into an
  `Arc` carried by `Snapshot`. Accept: FFT test, a C8 note has under -80 dB energy above Nyquist
  fold-back; every frame peaks at 1.0.
- **B2 Voice.** `crates/fader-core/src/model.rs` (`Instrument::Wave(WaveParams)` with serde
  defaults), `crates/fader-engine/src/voice/wavetable.rs`: two table oscillators with position,
  up to 7 unison voices (detune, spread), sub, noise, the existing 24 dB filter from `voice/bass.rs`,
  amp and filter envelopes. Fixed-size arrays only. Accept: pitch test like the spike, output
  bounded, 16 notes x 7 unison under 25% of a 64-frame block at 48 kHz in a bench.
- **B3 Modulation.** 2 LFOs (tempo sync), 1 mod envelope, 8 fixed mod slots (source, target,
  amount). Accept: LFO to position test shows the spectrum moving.
- **B4 Warp.** Bend, sync, mirror, phase-distort, FM from osc B. Accept: each mode stays bounded,
  no aliasing spike in the FFT test.
- **B5 UI and presets.** `crates/fader-app/src/` new `wave_editor.rs` (table drawn with the egui
  painter, 3D-ish stack of frames in Fader's colours), entry in `plugins.rs`, about 30 original
  presets in `fader-engine/src/wavetable/presets.rs`. Accept: screenshot check per `egui-ui-work`;
  the user listens.
- **B6 User tables.** Import any WAV as frames of 2048 (the common wavetable layout). We read the
  user's files; we never ship anyone else's tables.

Risks: CPU with unison, aliasing at high notes, sounding thin next to the commercial synths; the
editor UI is the biggest time cost.

### C. Drum kit v2

- **C1** `crates/fader-engine/src/kit/drums.rs`: render each kit piece at 4 velocity layers x 3
  round robins by varying the synthesis (pitch, noise seed, decay, drive) so hits are not identical.
- **C2** A kit map (piece, key on a GM-style drum map, velocity range, choke group) stored as an
  SFZ file next to the WAVs, so it plays through the multisampler (D) as one channel.
- **C3** Per-piece outputs to mixer inserts; existing cut groups for hats.
  Accept: velocity changes the layer (test on peak and spectrum), repeated hits differ, closed hat
  chokes the open hat, a beat renders. Risk: synthesised drums still not as real as recorded kits;
  free recorded kits with clear licences are to be checked (unverified).

### D. SFZ multisampler

- **D1 Parser.** `crates/fader-core/src/sfz.rs`: `<control> <global> <master> <group> <region>`,
  `#define`, `#include`, `default_path`, `sample`, `lokey/hikey/key`, `pitch_keycenter`,
  `lovel/hivel`, `tune/transpose/volume/pan`, `ampeg_attack/decay/sustain/release`,
  `loop_mode/loop_start/loop_end`, `seq_length/seq_position`, `trigger=release`, `group/off_by`.
  Unknown opcodes are counted and reported, not fatal. Accept: fixture tests; parse VSCO 2 CE, SSO
  and Salamander files (ignored tests) and report unknown opcodes.
- **D2 Load.** Reuse `crates/fader-engine/src/sample.rs` decoding; load every region's sample off
  the audio thread into an `Arc<SampleSet>` in `Snapshot`; build a 128 x 128 key/velocity to region
  table so note-on is a lookup, never a search or allocation.
- **D3 Voice.** `crates/fader-engine/src/voice/multi.rs`: region pick, round robin counters,
  release triggers, sustain pedal (CC64), loops. `Instrument::Multi(MultiParams { path, volume,
  tune, attack, release })` in the model; browser double-click on `.sfz` adds a channel.
  Accept: piano scale renders at the right pitches (autocorrelation test as in the spike),
  velocity switches layers, round robin rotates, release samples play on note-off.
- **D4 Free libraries.** "Get free instruments" panel: user-started download of VSCO 2 CE,
  SSO, Salamander into `~/Fader/Library/Instruments`, showing each licence and the CC-BY credit.
- **D5 Streaming.** For big libraries: preload the first ~0.5 s of each sample, stream the rest
  from a disk thread through an rtrb ring per voice. The audio thread never does I/O.
  Accept: a test that plays a long note from a file larger than the preload with the disk thread
  delayed, and counts underruns.

Risks: the SFZ opcode list is huge and libraries depend on odd ones; memory use before D5; SSO's
Sampling Plus terms if bundled.

## 5. The spike

A throwaway Cargo project outside this repo; its host code grew into `crates/fader-plugin`.

- `spike/` Rust host: `clack-host` 0.2.0, `clack-extensions` 0.2.0, `hound` 3.5.1.
- `plugins-1.4.0/` Surge XT 1.4.0 plugins-only tarball from the official GitHub release, sha256
  `0ab470f6...6187ad` matched the release digest. `plugins/` is 1.3.4 (md5 matched).
- `run-spike.sh` runs it with `HOME` and XDG folders inside `fakehome/` (Surge writes a
  `~/.Surge XT` folder) and with `DISPLAY` and `WAYLAND_DISPLAY` unset. No sound card is opened.

Command and output (Surge XT 1.4.0, 48 kHz, 256-frame blocks, 6 s):

```
./run-spike.sh
  in  port 0: 2 ch, "Sidechain"
  out port 0: 2 ch, "Output" (+ "Scene A", "Scene B")
  gui x11 embedded: true, x11 floating: false, wayland: false
state: saved 58663 bytes, reloaded, saved again 58663 bytes, identical: true
rendered 6.0 s (288000 frames) in 32.93ms: 182x realtime
peak 0.8766 (-1.1 dBFS), rms 0.1308 (-17.7 dBFS), non-zero samples 408088 of 576000 (70.8%), all finite: true
rms dBFS per 0.5 s: -14 -14 -20 -20 -20 -15 -15 -15 -37 -180 -240 -240
```

The loudness per half second follows the phrase: chord 0 to 1 s, single notes to 2.5 s, chord to
4 s, release tail, then silence. Pitch check on the WAV (autocorrelation): E4 328.8 Hz (329.6
expected), G4 393.4 Hz (392.0), C5 521.7 Hz (523.3); the error is the 1-sample lag step.
Output: `out/surge-xt-1.4.0.wav`, `out/surge-xt-1.4.0.wav.state`, logs in `out/`.

## 6. Decisions only the user can make

1. CLAP hosting first, adding `clack-host` and `clack-extensions` (MIT/Apache) to Fader: yes or no?
2. Plugin editors as separate floating X11 windows beside Fader (through XWayland), or knobs-only
   generic panels to start?
3. Does he own, or want to buy, any of Serum 2, Omnisphere, Pigments, Kontakt libraries, Keyscape,
   AD2, Xpand!2, ZENOLOGY? If yes: install Wine Staging 9.21 + yabridge (sudo, his call) and ask
   for VST3 hosting. If he owns Serum 2, he can check the Linux beta himself with his Xfer login.
4. Which free libraries to offer for download (sizes unchecked), and is the CC-BY credit and the
   Sampling Plus wording acceptable in the UI?
5. Names for Fader's own wavetable synth, multisampler and drum kit.
6. In-process plugins (a plugin crash closes Fader) now, or a sandboxed plugin process later?
7. LV2 needs `sudo apt install liblilv-dev`: wanted at all?

## 7. Could not verify

- Formats and access of the Serum 2 Linux beta (page needs a login).
- Vital's Linux formats (CLAP in particular) and whether the free download strictly needs an account.
- Vitalium's formats; Dexed's Linux binary on the release page.
- Prices of Omnisphere 3, Keyscape, Kontakt 8, Xpand!2 on vendor pages (NI and Spitfire product
  pages blocked my fetch; numbers above marked as dealer or snippet figures).
- Whether any of the Windows products actually run under yabridge today: nothing was installed.
- Decent Sampler's redistribution terms (EULA not read in full).
- Plugin editor windows on GNOME Wayland: designed, not tried.
- Library sizes for VSCO 2 CE, SSO, Salamander.

## Sources

1. https://xferrecords.com/products/serum-2/
2. https://xferrecords.com/forums/general/serum-2-linux-version-download-splice-rent-to-own
3. https://themusic.tech/company/serum (secondary, for the Rent-to-Own price and beta timeline)
4. https://xferrecords.com/forums/general/will-serum-ever-be-available-for-linux
5. https://github.com/robbert-vdh/yabridge/blob/master/README.md
6. https://github.com/robbert-vdh/yabridge/issues/413
7. https://www.spectrasonics.net/products/omnisphere/overview.php
8. https://www.arturia.com/products/software-instruments/pigments/overview
9. https://vital.audio/
10. https://vital.audio/presskit/ and https://www.kvraudio.com/product/vital-by-matt-tytel
11. https://github.com/mtytel/vital (README)
12. https://github.com/DISTRHO/DISTRHO-Ports/tree/master/ports-juce6.0
13. https://support.spitfireaudio.com/en/articles/11815498-linux-support-information
14. https://labs.spitfireaudio.com/
15. https://www.spitfireaudio.com/en-us/products/bbc-symphony-orchestra-discover and https://support.spitfireaudio.com/en/articles/11815834-bbc-symphony-orchestra-discover-faq
16. https://www.native-instruments.com/products/kontakt and https://www.native-instruments.com/products/kontakt-player
17. https://www.spectrasonics.net/products/keyscape/overview.php
18. https://www.xlnaudio.com/products/addictive_drums_2
19. https://www.airmusictech.com/virtual-instruments/xpand-2/
20. https://www.roland.com/us/products/rc_zenology/
21. https://github.com/robbert-vdh/yabridge/releases
22. https://github.com/surge-synthesizer/surge/releases/tag/v1.4.0
23. https://github.com/TheWaveWarden/odin2 (LICENSE, README, releases)
24. https://github.com/asb2m10/dexed
25. https://github.com/sfztools/sfizz
26. https://www.decentsamples.com/product/decent-sampler-plugin/
27. https://github.com/sgossner/VSCO-2-CE
28. https://github.com/peastman/sso (README, License section)
29. https://github.com/sfzinstruments/SalamanderGrandPiano (README, License section)
30. https://crates.io/crates/clack-host and https://github.com/prokopyl/clack
31. https://crates.io/crates/vst3 and https://github.com/coupler-rs/vst3-rs
32. https://crates.io/crates/livi
33. https://github.com/free-audio/clap
34. https://github.com/steinbergmedia/vst3sdk (LICENSE.txt and README)
35. https://github.com/lv2/lilv

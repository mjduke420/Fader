//! Keyboard shortcuts, the typing keyboard, MIDI controls and note recording.

use crate::app::{FaderApp, HeldNote, MidiEvent};
use crate::keys::TYPING;
use crate::piano_roll;
use crate::workspace::{Source, Workspace};
use eframe::egui::{self, Key};
use fader_core::{Instrument, Note, MAX_BPM, MIN_BPM, TICKS_PER_STEP};
use fader_engine::{midi_note_is_pad, midi_note_target, Command};
use fader_midi::{controller_default, realtime, MidiMap, Realtime, Target};
use std::sync::atomic::Ordering;

/// The pitch of the typing keyboard's Z key.
const TYPING_BASE: u8 = 48;
const TYPING_VELOCITY: u8 = 100;
const CUTOFF_RANGE: (f32, f32) = (40.0, 18_000.0);

/// The semitone a computer key plays, laid out like a piano over two rows.
fn typing_semitone(key: Key) -> Option<u8> {
    const LOWER: [Key; 13] = [
        Key::Z,
        Key::S,
        Key::X,
        Key::D,
        Key::C,
        Key::V,
        Key::G,
        Key::B,
        Key::H,
        Key::N,
        Key::J,
        Key::M,
        Key::Comma,
    ];
    const UPPER: [Key; 13] = [
        Key::Q,
        Key::Num2,
        Key::W,
        Key::Num3,
        Key::E,
        Key::R,
        Key::Num5,
        Key::T,
        Key::Num6,
        Key::Y,
        Key::Num7,
        Key::U,
        Key::I,
    ];
    let lower = LOWER.iter().position(|k| *k == key).map(|i| i as u8);
    let upper = UPPER.iter().position(|k| *k == key).map(|i| i as u8 + 12);
    lower.or(upper)
}

pub fn handle_keyboard(app: &mut FaderApp, ctx: &egui::Context) {
    let typing_text = ctx.wants_keyboard_input();
    let events = ctx.input(|i| i.events.clone());
    for event in events {
        // Ctrl+C / X / V arrive as their own events, not as keys.
        if !typing_text && app.view.workspace == Workspace::Write {
            match &event {
                egui::Event::Copy => {
                    piano_roll::copy(app, ctx);
                    continue;
                }
                egui::Event::Cut => {
                    piano_roll::cut(app, ctx);
                    continue;
                }
                egui::Event::Paste(_) if app.piano.can_paste() => {
                    piano_roll::paste(app);
                    continue;
                }
                _ => {}
            }
        }
        let egui::Event::Key {
            key,
            pressed,
            repeat,
            modifiers,
            ..
        } = event
        else {
            continue;
        };
        if repeat {
            continue;
        }
        // A key release always ends its note, even if Ctrl went down or a
        // text field took focus while it was held: otherwise the note hangs.
        if !pressed {
            if let Some(semitone) = typing_semitone(key) {
                let pitch = TYPING_BASE + semitone;
                app.send(Command::NoteOff { pitch });
                app.keys.release(TYPING, pitch);
                note_ended(app, pitch);
            }
            continue;
        }
        if typing_text {
            continue;
        }
        if modifiers.command {
            command_shortcut(app, key, modifiers.shift);
        } else if let Some(semitone) = typing_semitone(key) {
            let pitch = TYPING_BASE + semitone;
            let channel = app.view.selected;
            let played = app.project.locked_key(channel).nearest(pitch);
            app.keys.press(TYPING, pitch, channel, played);
            if app.vocoder_plays() {
                app.send(Command::VocoderKey {
                    pitch,
                    vel: TYPING_VELOCITY,
                });
                continue;
            }
            app.send(Command::NoteOn {
                channel,
                pitch,
                vel: TYPING_VELOCITY,
            });
            note_started(app, channel, played, pitch, TYPING_VELOCITY);
        } else {
            plain_shortcut(app, key);
        }
    }
}

fn command_shortcut(app: &mut FaderApp, key: Key, shift: bool) {
    match key {
        Key::Z if shift => app.redo(),
        Key::Z => app.undo(),
        Key::Y => app.redo(),
        Key::S if shift => app.save_as(),
        Key::S => app.save(),
        Key::O => app.open(),
        Key::N => app.new_project(),
        Key::A if app.view.workspace == Workspace::Write => piano_roll::select_all(app),
        _ => {}
    }
}

/// Plain keys: space plays, L switches pattern/song, F5 to F11 go to the
/// workspaces.
fn plain_shortcut(app: &mut FaderApp, key: Key) {
    let writing = app.view.workspace == Workspace::Write;
    match key {
        Key::Space => app.toggle_play(),
        Key::L => app.view.set_source(match app.view.source() {
            Source::Pattern => Source::Song,
            Source::Song | Source::Decks => Source::Pattern,
        }),
        Key::F5 => app.go(Workspace::Arrange),
        Key::F6 | Key::F7 => app.go(Workspace::Write),
        Key::F8 => {
            app.config.browser = !app.config.browser;
            app.save_config();
        }
        Key::F9 => app.go(Workspace::Mix),
        Key::F10 => app.go(Workspace::Record),
        Key::F11 => app.go(Workspace::Live),
        Key::Delete | Key::Backspace if writing && app.piano.has_selection() => {
            piano_roll::delete(app)
        }
        _ => {}
    }
}

pub fn handle_midi(app: &mut FaderApp) {
    while let Ok(event) = app.midi_rx.try_recv() {
        match event {
            MidiEvent::Seen { daw, message } => app.midi_seen(daw, message),
            MidiEvent::Message { daw, message } => midi_message(app, daw, message),
            MidiEvent::PadMode {
                mode,
                on_controller,
            } => app.set_pad_mode(mode, on_controller),
            MidiEvent::Pad { pad, pressed } => {
                if let Some(held) = app.pad_held.get_mut(pad) {
                    *held = pressed;
                }
            }
            MidiEvent::LivePad { pad, shift } => crate::live_control::pad_pressed(app, pad, shift),
            MidiEvent::Step(pad) => {
                let (pattern, channel) = (app.view.pattern, app.view.selected);
                if channel < app.project.channels.len() {
                    app.project.toggle_step(pattern, channel, pad as u32);
                }
            }
        }
    }
}

fn midi_message(app: &mut FaderApp, daw: bool, message: [u8; 3]) {
    if let Some(transport) = realtime(message) {
        match transport {
            Realtime::Start => app.play(),
            Realtime::Stop => app.stop(),
        }
    } else if let Some((source, _)) = MidiMap::control_change(message) {
        if let Some(target) = app.learn.take() {
            app.config.midi_map.bind(source, target);
            app.view.status = format!(
                "{} is now on CC {} (channel {})",
                target.label(),
                source.cc,
                source.channel + 1
            );
            app.save_config();
        } else if let Some((target, value)) = app.config.midi_map.lookup(message) {
            apply_target(app, target, value);
        } else if app.view.live && crate::live_control::controller(app, message) {
            // Live mode: knobs work the decks, the mod strip the crossfader.
        } else if let Some((target, value)) = controller_default(message) {
            apply_target(app, target, value);
        }
    } else if !daw {
        midi_note(app, message);
    }
}

/// Notes already sound through the engine; here they are only recorded.
fn midi_note(app: &mut FaderApp, message: [u8; 3]) {
    let [status, key, vel] = message;
    match status & 0xF0 {
        // The engine gave this key to the vocoder.
        0x90 if vel > 0 && !midi_note_is_pad(status) && app.vocoder_plays() => {
            let channel = app.view.selected;
            let pitch = app.project.locked_key(channel).nearest(key);
            app.keys.press(status & 0x0F, key, channel, pitch);
        }
        0x90 if vel > 0 => {
            let (channel, mut pitch) = midi_note_target(
                status & 0x0F,
                key,
                app.project.channels.len(),
                app.view.selected,
            );
            // As the engine plays it: pads are not notes, so are left alone.
            if !midi_note_is_pad(status) {
                pitch = app.project.locked_key(channel).nearest(pitch);
            }
            app.played.insert(channel, std::time::Instant::now());
            app.keys.press(status & 0x0F, key, channel, pitch);
            note_started(app, channel, pitch, key, vel);
        }
        0x80 | 0x90 => {
            app.keys.release(status & 0x0F, key);
            note_ended(app, key);
        }
        _ => {}
    }
}

fn can_record(app: &FaderApp) -> bool {
    app.view.recording && app.view.pattern_mode() && app.is_playing()
}

fn note_started(app: &mut FaderApp, channel: usize, pitch: u8, key: u8, vel: u8) {
    if can_record(app) {
        let start = app.shared.tick.load(Ordering::Relaxed);
        // Drum hits go straight onto a step; held notes wait for the release.
        let one_shot = matches!(
            app.project.channels.get(channel).map(|c| &c.instrument),
            Some(Instrument::Sampler(sampler)) if sampler.one_shot
        );
        if one_shot {
            app.project
                .record_hit(app.view.pattern, channel, pitch, vel, start);
            return;
        }
        app.held.insert(
            key,
            HeldNote {
                channel,
                pitch,
                vel,
                start,
            },
        );
    }
}

fn note_ended(app: &mut FaderApp, key: u8) {
    let Some(held) = app.held.remove(&key) else {
        return;
    };
    if held.channel >= app.project.channels.len() {
        return;
    }
    let now = app.shared.tick.load(Ordering::Relaxed);
    let total = app.project.pattern_ticks(app.view.pattern);
    let (start, len) = recorded_span(held.start, now, total);
    if let Some(pattern) = app.project.patterns.get_mut(app.view.pattern) {
        pattern.notes_mut(held.channel).push(Note {
            start,
            len,
            pitch: held.pitch,
            vel: held.vel.clamp(1, 127),
            pan: 0.0,
            slide: false,
        });
    }
}

/// Where a played note lands in a looping pattern: start and length snapped
/// to the step grid, at least one step long. `now` may have wrapped past the
/// end of the pattern since `start`.
fn recorded_span(start: u32, now: u32, total: u32) -> (u32, u32) {
    let snap = |ticks: u32| (ticks + TICKS_PER_STEP / 2) / TICKS_PER_STEP * TICKS_PER_STEP;
    let total = total.max(TICKS_PER_STEP);
    let played = if now >= start {
        now - start
    } else {
        now + total - start.min(total)
    };
    (snap(start) % total, snap(played).max(TICKS_PER_STEP))
}

fn apply_target(app: &mut FaderApp, target: Target, value: u8) {
    if target.is_button() {
        if value > 0 {
            press(app, target);
        }
        return;
    }
    let amount = value as f32 / 127.0;
    let channel = app.project.channels.get_mut(app.view.selected);
    match target {
        Target::Tempo => app.project.bpm = (MIN_BPM + amount * (MAX_BPM - MIN_BPM)).round(),
        Target::MasterVolume => app.project.mixer[0].volume = amount * 1.25,
        Target::MixerVolume(track) if track < app.project.mixer.len() => {
            app.project.mixer[track].volume = amount * 1.25
        }
        Target::SelectedVolume => {
            if let Some(channel) = channel {
                channel.volume = amount * 1.25;
            }
        }
        Target::SelectedPan => {
            if let Some(channel) = channel {
                channel.pan = amount * 2.0 - 1.0;
            }
        }
        Target::SelectedCutoff => {
            let cutoff = CUTOFF_RANGE.0 * (CUTOFF_RANGE.1 / CUTOFF_RANGE.0).powf(amount);
            match channel.map(|c| &mut c.instrument) {
                Some(Instrument::Synth(synth)) => synth.cutoff = cutoff,
                Some(Instrument::Bass(bass)) => bass.cutoff = cutoff,
                _ => {}
            }
        }
        Target::SelectedResonance => match channel.map(|c| &mut c.instrument) {
            Some(Instrument::Synth(synth)) => synth.resonance = amount,
            Some(Instrument::Bass(bass)) => bass.resonance = amount,
            _ => {}
        },
        Target::MixerVolume(_)
        | Target::TogglePlay
        | Target::ToggleRecord
        | Target::RecordVoice
        | Target::ToggleVocoder
        | Target::PrevChannel
        | Target::NextChannel => {}
    }
}

/// In live mode up and down move through the pattern list instead of the
/// channels, which the decks do not use.
fn browsing(app: &FaderApp) -> bool {
    app.view.live
}

fn press(app: &mut FaderApp, target: Target) {
    let last = app.project.channels.len().saturating_sub(1);
    match target {
        Target::TogglePlay => app.toggle_play(),
        Target::ToggleRecord if app.view.live => crate::live_control::toggle_loading(app),
        Target::ToggleRecord => app.toggle_record(),
        Target::RecordVoice => app.toggle_take(),
        Target::ToggleVocoder => app.project.voice.vocoder.on ^= true,
        Target::PrevChannel if browsing(app) => crate::live_control::browse(app, -1),
        Target::NextChannel if browsing(app) => crate::live_control::browse(app, 1),
        Target::PrevChannel => app.view.selected = app.view.selected.saturating_sub(1),
        Target::NextChannel => app.view.selected = (app.view.selected + 1).min(last),
        Target::Tempo
        | Target::MasterVolume
        | Target::SelectedVolume
        | Target::SelectedPan
        | Target::SelectedCutoff
        | Target::SelectedResonance
        | Target::MixerVolume(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fader_core::TICKS_PER_BAR;

    #[test]
    fn typing_keys_form_two_octaves() {
        assert_eq!(typing_semitone(Key::Z), Some(0));
        assert_eq!(typing_semitone(Key::S), Some(1));
        assert_eq!(typing_semitone(Key::Comma), Some(12));
        assert_eq!(typing_semitone(Key::Q), Some(12));
        assert_eq!(typing_semitone(Key::I), Some(24));
        assert_eq!(typing_semitone(Key::Space), None);
    }

    #[test]
    fn recorded_notes_snap_to_the_step_grid() {
        let step = TICKS_PER_STEP;
        assert_eq!(
            recorded_span(step + 3, 3 * step + 2, TICKS_PER_BAR),
            (step, 2 * step)
        );
        assert_eq!(
            recorded_span(step - 2, step + 1, TICKS_PER_BAR),
            (step, step)
        );
    }

    #[test]
    fn recorded_note_that_wraps_the_loop_keeps_its_length() {
        let step = TICKS_PER_STEP;
        let start = TICKS_PER_BAR - step;
        assert_eq!(recorded_span(start, step, TICKS_PER_BAR), (start, 2 * step));
    }

    #[test]
    fn recorded_note_started_on_the_last_half_step_wraps_to_the_top() {
        assert_eq!(recorded_span(TICKS_PER_BAR - 2, 10, TICKS_PER_BAR).0, 0);
    }
}

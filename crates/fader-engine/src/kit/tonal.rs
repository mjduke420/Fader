//! Pitched instruments, each rendered at one root note; the sampler pitches
//! them across the keyboard.

use super::dsp::{decay, frames, mono, note_freq, stereo, time, Noise, Phase, Svf};
use std::f32::consts::TAU;

/// Root notes, as MIDI numbers.
pub const BASS_ROOT: u8 = 36;
pub const KEYS_ROOT: u8 = 60;
pub const BELL_ROOT: u8 = 72;

/// A level that rises over `attack` and falls over `release` before `end`.
fn gate(t: f32, attack: f32, release: f32, end: f32) -> f32 {
    let rise = if attack > 0.0 {
        (t / attack).min(1.0)
    } else {
        1.0
    };
    let fall = ((end - t) / release).clamp(0.0, 1.0);
    rise * fall
}

fn render_mono(seconds: f32, mut frame: impl FnMut(f32) -> f32) -> Vec<f32> {
    mono(
        &(0..frames(seconds))
            .map(|i| frame(time(i)))
            .collect::<Vec<_>>(),
    )
}

fn render_stereo(seconds: f32, mut frame: impl FnMut(f32) -> (f32, f32)) -> Vec<f32> {
    let (left, right): (Vec<f32>, Vec<f32>) = (0..frames(seconds)).map(|i| frame(time(i))).unzip();
    stereo(&left, &right)
}

/// Detunes a frequency by `cents`.
fn cents(freq: f32, cents: f32) -> f32 {
    freq * 2f32.powf(cents / 1200.0)
}

pub fn bass_pluck() -> Vec<f32> {
    let f = note_freq(BASS_ROOT);
    let (mut saw, mut sub) = (Phase::default(), Phase::default());
    let mut filter = Svf::default();
    render_mono(2.0, |t| {
        let raw = saw.saw(f) * 0.6 + sub.sine(f) * 0.5;
        let cutoff = 180.0 + 2_500.0 * decay(t, 0.08);
        filter.process(raw, cutoff, 1.2).low * decay(t, 1.0)
    })
}

pub fn sub_bass() -> Vec<f32> {
    let f = note_freq(BASS_ROOT);
    let (mut fundamental, mut second) = (Phase::default(), Phase::default());
    render_mono(2.5, |t| {
        let raw = fundamental.sine(f) + second.sine(f * 2.0) * 0.15;
        (raw * 1.3).tanh() * gate(t, 0.005, 0.3, 2.5)
    })
}

/// A Rhodes-like electric piano from two-operator FM, with a bright tine.
pub fn electric_piano() -> Vec<f32> {
    let f = note_freq(KEYS_ROOT);
    let (mut modulator, mut tine) = (Phase::default(), Phase::default());
    let mut carrier = 0.0f32;
    render_mono(3.0, |t| {
        let index = 2.5 * decay(t, 0.4);
        let m = modulator.sine(f) * index;
        carrier = (carrier + f / super::dsp::RATE).fract();
        let body = (carrier * TAU + m).sin() * decay(t, 1.5);
        body + tine.sine(f * 14.0) * decay(t, 0.05) * 0.15
    })
}

pub fn bell() -> Vec<f32> {
    let f = note_freq(BELL_ROOT);
    let mut modulator = Phase::default();
    let mut carrier = 0.0f32;
    render_mono(4.0, |t| {
        let m = modulator.sine(f * 3.5) * 4.0 * decay(t, 1.5);
        carrier = (carrier + f / super::dsp::RATE).fract();
        (carrier * TAU + m).sin() * decay(t, 1.2)
    })
}

/// A plucked string by the Karplus-Strong method: a burst of noise
/// circulating through a short, softening delay line.
pub fn pluck() -> Vec<f32> {
    let f = note_freq(KEYS_ROOT);
    let len = (super::dsp::RATE / f).round() as usize;
    let mut noise = Noise::new(71);
    let mut line: Vec<f32> = (0..len).map(|_| noise.next()).collect();
    let mut pos = 0;
    render_mono(2.0, |_| {
        let next = (pos + 1) % len;
        let out = line[pos];
        line[pos] = 0.996 * 0.5 * (line[pos] + line[next]);
        pos = next;
        out
    })
}

pub fn saw_lead() -> Vec<f32> {
    let f = note_freq(KEYS_ROOT);
    let mut oscs = [Phase::default(); 3];
    let (mut left_filter, mut right_filter) = (Svf::default(), Svf::default());
    render_stereo(2.5, |t| {
        let left = oscs[0].saw(cents(f, -8.0));
        let right = oscs[1].saw(cents(f, 8.0));
        let centre = oscs[2].saw(f);
        let amp = gate(t, 0.01, 0.15, 2.5);
        let l = left_filter.process(left + centre * 0.7, 4_000.0, 0.8).low;
        let r = right_filter.process(right + centre * 0.7, 4_000.0, 0.8).low;
        (l * amp, r * amp)
    })
}

pub fn warm_pad() -> Vec<f32> {
    const DETUNE: [f32; 6] = [-14.0, -9.0, -4.0, 4.0, 9.0, 14.0];
    let f = note_freq(KEYS_ROOT);
    let mut oscs = [Phase::default(); 6];
    let (mut left_filter, mut right_filter) = (Svf::default(), Svf::default());
    render_stereo(4.5, |t| {
        let voices: Vec<f32> = oscs
            .iter_mut()
            .zip(DETUNE)
            .map(|(osc, d)| osc.saw(cents(f, d)))
            .collect();
        // Lower-tuned voices lean left, higher ones right.
        let left: f32 = voices[..3].iter().sum::<f32>() + voices[3..].iter().sum::<f32>() * 0.4;
        let right: f32 = voices[3..].iter().sum::<f32>() + voices[..3].iter().sum::<f32>() * 0.4;
        let amp = gate(t, 0.5, 0.8, 4.5);
        let l = left_filter.process(left, 1_500.0, 0.7).low;
        let r = right_filter.process(right, 1_500.0, 0.7).low;
        (l * amp, r * amp)
    })
}

/// A drawbar organ: sine partials with a gentle vibrato.
pub fn organ() -> Vec<f32> {
    const DRAWBARS: [(f32, f32); 5] = [(0.5, 0.5), (1.0, 1.0), (2.0, 0.6), (3.0, 0.4), (4.0, 0.3)];
    let f = note_freq(KEYS_ROOT);
    let mut partials = [Phase::default(); 5];
    let mut vibrato = Phase::default();
    render_mono(2.5, |t| {
        let wobble = 1.0 + vibrato.sine(6.0) * 0.002;
        let sum: f32 = partials
            .iter_mut()
            .zip(DRAWBARS)
            .map(|(p, (ratio, level))| p.sine(f * ratio * wobble) * level)
            .sum();
        sum * gate(t, 0.008, 0.08, 2.5)
    })
}

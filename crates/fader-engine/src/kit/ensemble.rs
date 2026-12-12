//! Ensemble instruments: a choir singing "aah", a brass section, and an 80s
//! synth bass. Rendered once at a root note, like the rest of the kit; the
//! sampler plays them across the keyboard.

use super::dsp::{decay, frames, mono, note_freq, stereo, time, Noise, Phase, Svf};
use super::tonal::{BASS_ROOT, KEYS_ROOT};

/// Formants of the vowel "aah": centre frequency, sharpness (filter Q) and
/// level. They give a buzz the shape of a voice.
const AAH: [(f32, f32, f32); 4] = [
    (730.0, 6.0, 1.0),
    (1_090.0, 8.0, 0.55),
    (2_440.0, 12.0, 0.3),
    (3_400.0, 14.0, 0.12),
];
/// Each singer's tuning in cents and vibrato rate in hertz.
const SINGERS: [(f32, f32); 6] = [
    (-11.0, 5.1),
    (-6.0, 5.6),
    (-2.0, 4.8),
    (3.0, 5.3),
    (7.0, 5.9),
    (12.0, 5.0),
];
const CHOIR_SECONDS: f32 = 5.0;

/// Players in the brass section: tuning in cents.
const PLAYERS: [f32; 4] = [-9.0, -3.0, 4.0, 10.0];
const HORN_SECONDS: f32 = 3.0;

const BASS_SECONDS: f32 = 1.6;

/// A level that rises over `attack` and falls over `release` before `end`.
fn gate(t: f32, attack: f32, release: f32, end: f32) -> f32 {
    let rise = (t / attack.max(1e-4)).min(1.0);
    let fall = ((end - t) / release).clamp(0.0, 1.0);
    rise * fall
}

fn cents(freq: f32, cents: f32) -> f32 {
    freq * 2f32.powf(cents / 1200.0)
}

/// One singer: a buzz at the voice's pitch (with vibrato) and a little
/// breath, shaped into "aah" by the formant filters.
struct Singer {
    buzz: Phase,
    vibrato: Phase,
    breath: Noise,
    formants: [Svf; 4],
    detune: f32,
    rate: f32,
}

impl Singer {
    fn new(detune: f32, rate: f32, seed: u32) -> Self {
        Self {
            buzz: Phase::default(),
            vibrato: Phase::default(),
            breath: Noise::new(seed),
            formants: Default::default(),
            detune,
            rate,
        }
    }

    fn sing(&mut self, freq: f32, t: f32) -> f32 {
        // Vibrato fades in, as singers lean into a held note.
        let depth = 14.0 * (t / 0.8).min(1.0);
        let wobble = self.vibrato.sine(self.rate) * depth;
        let source = self.buzz.saw(cents(freq, self.detune + wobble)) + self.breath.next() * 0.08;
        self.formants
            .iter_mut()
            .zip(AAH)
            .map(|(filter, (centre, q, level))| filter.process(source, centre, q).band * level)
            .sum()
    }
}

/// A choir of six voices singing "aah", spread across the stereo field.
pub fn choir() -> Vec<f32> {
    let f = note_freq(KEYS_ROOT);
    let mut singers: Vec<Singer> = SINGERS
        .iter()
        .enumerate()
        .map(|(i, &(detune, rate))| Singer::new(detune, rate, 97 + i as u32 * 31))
        .collect();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for i in 0..frames(CHOIR_SECONDS) {
        let t = time(i);
        let amp = gate(t, 0.35, 0.9, CHOIR_SECONDS);
        let (mut l, mut r) = (0.0, 0.0);
        for (k, singer) in singers.iter_mut().enumerate() {
            let voice = singer.sing(f, t);
            // Singers stand from left to right.
            let pan = k as f32 / (SINGERS.len() - 1) as f32;
            l += voice * (1.0 - pan * 0.7);
            r += voice * (0.3 + pan * 0.7);
        }
        left.push(l * amp);
        right.push(r * amp);
    }
    stereo(&left, &right)
}

/// A brass section: detuned saws that scoop up into the note, with a quick
/// bright "blat" from the filter and vibrato that arrives late.
pub fn horns() -> Vec<f32> {
    let f = note_freq(KEYS_ROOT);
    let mut players = [Phase::default(); PLAYERS.len()];
    let mut vibrato = Phase::default();
    let (mut left_filter, mut right_filter) = (Svf::default(), Svf::default());
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for i in 0..frames(HORN_SECONDS) {
        let t = time(i);
        let scoop = -35.0 * decay(t, 0.03);
        let late = ((t - 0.5) / 0.6).clamp(0.0, 1.0);
        let wobble = vibrato.sine(5.5) * 9.0 * late;
        let v: Vec<f32> = players
            .iter_mut()
            .zip(PLAYERS)
            .map(|(p, d)| p.saw(cents(f, d + scoop + wobble)))
            .collect();
        let l = v[0] + v[1] * 0.6 + v[2] * 0.4;
        let r = v[3] + v[2] * 0.6 + v[1] * 0.4;
        // Opens bright on the attack, then settles warmer.
        let cutoff = 1_400.0 + 2_600.0 * decay(t, 0.12);
        let amp = gate(t, 0.04, 0.2, HORN_SECONDS) * 0.32;
        left.push(left_filter.process(l, cutoff, 0.9).low * amp);
        right.push(right_filter.process(r, cutoff, 0.9).low * amp);
    }
    stereo(&left, &right)
}

/// An 80s synth bass: two detuned saws and a square for weight, through a
/// resonant low-pass that snaps shut after each note starts.
pub fn eighties_bass() -> Vec<f32> {
    let f = note_freq(BASS_ROOT);
    let (mut a, mut b, mut sub) = (Phase::default(), Phase::default(), Phase::default());
    let mut filter = Svf::default();
    let samples: Vec<f32> = (0..frames(BASS_SECONDS))
        .map(|i| {
            let t = time(i);
            let raw =
                a.saw(cents(f, -7.0)) * 0.5 + b.saw(cents(f, 7.0)) * 0.5 + sub.square(f) * 0.35;
            let cutoff = 220.0 + 3_200.0 * decay(t, 0.09);
            let shaped = filter.process(raw, cutoff, 2.2).low;
            (shaped * 1.6).tanh() * gate(t, 0.003, 0.25, BASS_SECONDS) * 0.8
        })
        .collect();
    mono(&samples)
}

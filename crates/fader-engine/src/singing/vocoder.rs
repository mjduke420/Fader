//! The vocoder: a synth chord played from the keyboard, split into bands,
//! with each band as loud as the same band of the voice. The synth sings
//! the words.

use super::filter::Filter;
use crate::voice::oscillator;
use fader_core::{VocoderFx, Wave};

const BANDS: usize = 24;
const LOWEST_BAND: f32 = 110.0;
const HIGHEST_BAND: f32 = 8_500.0;
/// How narrow each of a band's two filters is.
const BAND_Q: f32 = 4.0;
/// Seconds a band takes to follow the voice up and down: fast enough for
/// consonants, slow enough not to buzz.
const RISE: f32 = 0.003;
const FALL: f32 = 0.022;
/// S, T and breath sit above this; a synth cannot make them, so some of
/// the voice's own are let through.
const HISS_FROM: f32 = 5_000.0;
const KEYS: usize = 8;
/// Two oscillators a key, this far apart in semitones, for width.
const DETUNE: f32 = 0.08;
const KEY_ATTACK: f32 = 0.008;
const KEY_RELEASE: f32 = 0.09;
/// Brings the result up to about the level of the voice that shaped it.
const MAKE_UP: f32 = 14.0;
/// A square wave is this much louder than a saw, so it is turned down.
const SQUARE_LEVEL: f32 = 0.7;

#[derive(Clone, Copy, Default)]
struct Key {
    note: u8,
    /// The keys holding this note, a bit each: with a scale lock two keys
    /// can share one, and it lasts until both are let go.
    held: u128,
    /// 0 is a free slot.
    level: f32,
    loudness: f32,
    phase: [f32; 2],
    age: u64,
}

struct Band {
    voice: [Filter; 2],
    synth: [Filter; 2],
    level: f32,
    gain: f32,
}

pub struct Vocoder {
    bands: Vec<Band>,
    hiss: [Filter; 2],
    keys: [Key; KEYS],
    age: u64,
    rate: f32,
    rng: u32,
}

impl Vocoder {
    pub fn new(rate: f32) -> Self {
        let top = HIGHEST_BAND.min(rate * 0.4);
        let bands = (0..BANDS)
            .map(|k| {
                let place = k as f32 / (BANDS - 1) as f32;
                let hz = LOWEST_BAND * (top / LOWEST_BAND).powf(place);
                let filter = Filter::band_pass(hz, BAND_Q, rate);
                Band {
                    voice: [filter; 2],
                    synth: [filter; 2],
                    level: 0.0,
                    // A synth's harmonics fade as they rise; this evens
                    // them out, so the words come from the voice alone.
                    gain: (hz / 500.0).sqrt(),
                }
            })
            .collect();
        Self {
            bands,
            hiss: [
                Filter::high_pass(HISS_FROM, 0.54, rate),
                Filter::high_pass(HISS_FROM, 1.31, rate),
            ],
            keys: [Key::default(); KEYS],
            age: 0,
            rate,
            rng: 1,
        }
    }

    /// Sings `note` for as long as the key `src` is held.
    pub fn press(&mut self, note: u8, src: u8, velocity: u8) {
        self.age += 1;
        self.release(src);
        // The same note again, a free slot, or the longest-held key's.
        let slot = self
            .keys
            .iter()
            .position(|k| (k.level > 0.0 || k.held != 0) && k.note == note)
            .or_else(|| self.keys.iter().position(|k| k.level <= 0.0 && k.held == 0))
            .or_else(|| (0..KEYS).min_by_key(|&k| (self.keys[k].held != 0, self.keys[k].age)));
        let Some(key) = slot.map(|slot| &mut self.keys[slot]) else {
            return;
        };
        if key.note != note {
            key.held = 0;
        }
        key.note = note;
        key.held |= 1 << (src & 127);
        key.age = self.age;
        // The voice sets the loudness; velocity only leans on it.
        key.loudness = 0.6 + 0.4 * f32::from(velocity.min(127)) / 127.0;
    }

    pub fn release(&mut self, src: u8) {
        self.keys
            .iter_mut()
            .for_each(|k| k.held &= !(1 << (src & 127)));
    }

    pub fn release_all(&mut self) {
        self.keys.iter_mut().for_each(|k| k.held = 0);
    }

    /// Replaces the voice in `buf` with the synth shaped by it. `bend` is
    /// the pitch wheel, in semitones.
    pub fn process(&mut self, settings: &VocoderFx, bend: f32, buf: &mut [f32]) {
        let mut steps = [[0.0f32; 2]; KEYS];
        for (step, key) in steps.iter_mut().zip(&self.keys) {
            let hz = |off: f32| 440.0 * 2f32.powf((f32::from(key.note) - 69.0 + bend + off) / 12.0);
            *step = [-DETUNE / 2.0, DETUNE / 2.0].map(|off| (hz(off) / self.rate).min(0.45));
        }
        let rise = 1.0 / (KEY_ATTACK * self.rate);
        let fall = 1.0 / (KEY_RELEASE * self.rate);
        let follow = |seconds: f32| 1.0 - (-1.0 / (seconds * self.rate)).exp();
        let (up, down) = (follow(RISE), follow(FALL));
        for sample in buf {
            let voice = *sample;
            let synth = self.synth(settings.wave, &steps, rise, fall);
            let mut sum = 0.0;
            for band in &mut self.bands {
                let heard = band.voice[0].run(voice);
                let heard = band.voice[1].run(heard).abs();
                let speed = if heard > band.level { up } else { down };
                band.level += (heard - band.level) * speed;
                let played = band.synth[0].run(synth);
                sum += band.synth[1].run(played) * band.level * band.gain;
            }
            let hiss = self.hiss[0].run(voice);
            let hiss = self.hiss[1].run(hiss);
            *sample = sum * MAKE_UP + hiss * settings.clarity * self.playing();
        }
    }

    /// The keys being held, as one sample of sound.
    #[inline]
    fn synth(&mut self, wave: Wave, steps: &[[f32; 2]; KEYS], rise: f32, fall: f32) -> f32 {
        let (mut sum, mut keys) = (0.0, 0.0f32);
        for (key, steps) in self.keys.iter_mut().zip(steps) {
            key.level = if key.held != 0 {
                (key.level + rise).min(1.0)
            } else {
                (key.level - fall).max(0.0)
            };
            if key.level <= 0.0 {
                continue;
            }
            keys += key.level;
            for (phase, step) in key.phase.iter_mut().zip(steps) {
                sum += oscillator(wave, *phase, *step, &mut self.rng) * key.level * key.loudness;
                *phase = (*phase + step).fract();
            }
        }
        // A chord is about as loud as a single note.
        let level = if wave == Wave::Square {
            SQUARE_LEVEL
        } else {
            1.0
        };
        sum * level * 0.5 / keys.max(1.0).sqrt()
    }

    /// How far down the loudest key is: hiss is only let through with a key.
    #[inline]
    fn playing(&self) -> f32 {
        self.keys.iter().fold(0.0, |most, k| k.level.max(most))
    }
}

#[cfg(test)]
mod tests {
    use super::super::pitch::{note_of, PitchFinder};
    use super::super::test_voice::{sing, Vowel};
    use super::*;

    const RATE: f32 = 44_100.0;

    fn vocode(keys: &[u8], settings: &VocoderFx, mut audio: Vec<f32>) -> Vec<f32> {
        let mut vocoder = Vocoder::new(RATE);
        keys.iter().for_each(|&k| vocoder.press(k, k, 100));
        for block in audio.chunks_mut(64) {
            vocoder.process(settings, 0.0, block);
        }
        audio
    }

    fn rms(audio: &[f32]) -> f32 {
        (audio.iter().map(|s| s * s).sum::<f32>() / audio.len() as f32).sqrt()
    }

    fn level_at(audio: &[f32], hz: f32) -> f32 {
        let mut filters = [Filter::band_pass(hz, 4.0, RATE); 2];
        let through: Vec<f32> = audio
            .iter()
            .map(|&s| {
                let first = filters[0].run(s);
                filters[1].run(first)
            })
            .collect();
        rms(&through[through.len() / 2..])
    }

    fn on() -> VocoderFx {
        VocoderFx {
            on: true,
            ..VocoderFx::default()
        }
    }

    #[test]
    fn the_keyboard_sets_the_pitch_whatever_is_sung() {
        for key in [45, 52, 60, 67] {
            let audio = vocode(&[key], &on(), sing(Vowel::Ah, 0.8, RATE, |_| 137.0));
            let mut finder = PitchFinder::new(RATE);
            let mut notes: Vec<f32> = audio
                .iter()
                .filter_map(|&s| finder.push(s))
                .flatten()
                .map(note_of)
                .collect();
            notes.sort_by(f32::total_cmp);
            let middle = notes[notes.len() / 2];
            assert!(
                (middle - f32::from(key)).abs() < 0.25,
                "key {key} came out at {middle}"
            );
        }
    }

    #[test]
    fn no_key_or_no_voice_is_silence() {
        let sung = sing(Vowel::Ah, 0.4, RATE, |_| 140.0);
        assert!(rms(&vocode(&[], &on(), sung)) < 1e-6);
        assert!(rms(&vocode(&[60, 64, 67], &on(), vec![0.0; 20_000])) < 1e-6);
    }

    #[test]
    fn the_words_come_through() {
        // "Ah" is strong near 1 kHz and "ee" near 2.5 kHz; a vocoder that
        // works keeps that difference on the same chord.
        let balance = |vowel| {
            let audio = vocode(&[45, 52, 57], &on(), sing(vowel, 0.6, RATE, |_| 130.0));
            level_at(&audio, 2_500.0) / level_at(&audio, 900.0)
        };
        let (ah, ee) = (balance(Vowel::Ah), balance(Vowel::Ee));
        assert!(ee > ah * 4.0, "ah {ah}, ee {ee}");
    }

    #[test]
    fn it_is_about_as_loud_as_the_voice() {
        for keys in [&[48u8][..], &[48, 55, 60, 64]] {
            for wave in [Wave::Saw, Wave::Square] {
                let sung = sing(Vowel::Ah, 0.6, RATE, |_| 130.0);
                let audio = vocode(keys, &VocoderFx { wave, ..on() }, sung.clone());
                let ratio = rms(&audio[8_000..]) / rms(&sung[8_000..]);
                assert!((0.4..1.6).contains(&ratio), "{keys:?} {wave:?}: {ratio}");
            }
        }
    }

    #[test]
    fn letting_go_of_the_keys_ends_the_sound_and_keys_never_stick() {
        let mut vocoder = Vocoder::new(RATE);
        // More keys than slots, then all let go.
        (40..60).for_each(|k| vocoder.press(k, k, 100));
        (40..60).for_each(|k| vocoder.release(k));
        let mut audio = sing(Vowel::Ah, 0.6, RATE, |_| 130.0);
        for block in audio.chunks_mut(64) {
            vocoder.process(&on(), 0.0, block);
        }
        assert!(rms(&audio[audio.len() / 2..]) < 1e-5);
    }

    #[test]
    fn two_keys_on_one_note_hold_it_until_both_are_let_go() {
        let mut vocoder = Vocoder::new(48_000.0);
        let sung = |v: &Vocoder| {
            let held = v.keys.iter().filter(|k| k.held != 0);
            held.map(|k| k.note).collect::<Vec<_>>()
        };
        vocoder.press(60, 60, 100);
        vocoder.press(60, 61, 100);
        assert_eq!(sung(&vocoder), [60], "one note, not two on top");
        vocoder.release(60);
        assert_eq!(sung(&vocoder), [60]);
        vocoder.release(61);
        assert!(sung(&vocoder).is_empty());
    }
}

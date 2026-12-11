//! The bass synth voice: oscillators and a sub into a 24 dB resonant
//! low-pass swept by its own envelope, then drive.

use super::{oscillator, Voice};
use fader_core::BassParams;
use std::f32::consts::{PI, SQRT_2, TAU};

/// Headroom so a driven, resonant bass does not clip the bus.
const BASS_GAIN: f32 = 0.35;

/// Coefficients of one trapezoidal state-variable low-pass stage.
#[derive(Clone, Copy)]
struct Stage {
    a1: f32,
    a2: f32,
    a3: f32,
}

impl Stage {
    fn new(g: f32, k: f32) -> Self {
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        Self { a1, a2, a3: g * a2 }
    }

    #[inline]
    fn run(self, x: f32, ic1: &mut f32, ic2: &mut f32) -> f32 {
        let v3 = x - *ic2;
        let v1 = self.a1 * *ic1 + self.a2 * v3;
        let v2 = *ic2 + self.a2 * *ic1 + self.a3 * v3;
        *ic1 = 2.0 * v1 - *ic1;
        *ic2 = 2.0 * v2 - *ic2;
        v2
    }
}

impl Voice {
    pub(super) fn render_bass(
        &mut self,
        p: &BassParams,
        rate: f32,
        pitch_ratio: f32,
        gains: (f32, f32),
        out: &mut [f32],
    ) {
        let attack = 1.0 / (p.attack.max(0.001) * rate);
        let decay = 1.0 - (-1.0 / (p.decay.max(0.001) * rate)).exp();
        let release = 1.0 - (-1.0 / (p.release.max(0.001) * rate)).exp();
        let filter_fall = (-1.0 / (p.env_decay.max(0.001) * rate)).exp();
        let freq = 440.0 * 2f32.powf((f32::from(self.pitch) - 69.0) / 12.0) * pitch_ratio;
        let inc = (freq / rate).min(0.49);
        let inc_reese = (inc * 2f32.powf(p.detune / 1200.0)).min(0.49);
        let inc_sub = inc;
        let osc_mix = 1.0 / (1.0 + p.reese + p.sub);
        // Resonance lives on the second stage; the first is a plain
        // Butterworth, so together they make a steep 24 dB slope.
        let resonance_k = 2.0 - 1.95 * p.resonance.clamp(0.0, 1.0);
        let drive = 1.0 + p.drive.clamp(0.0, 1.0) * 6.0;
        let drive_norm = 1.0 / drive.tanh();
        for frame in out.chunks_exact_mut(2) {
            if !self.gate() {
                continue;
            }
            if !self.step_envelope(attack, decay, p.sustain, release) {
                return;
            }
            let mut x = oscillator(p.wave, self.phase[0], inc, &mut self.rng);
            if p.reese > 0.0 {
                x += p.reese * oscillator(p.wave, self.phase[1], inc_reese, &mut self.rng);
            }
            x += p.sub * (TAU * self.phase[2]).sin();
            x *= osc_mix;
            for (phase, step) in self.phase.iter_mut().zip([inc, inc_reese, inc_sub]) {
                *phase = (*phase + step).fract();
            }

            let cutoff = (p.cutoff * 2f32.powf(p.env_amount * self.fenv)).clamp(20.0, rate * 0.45);
            self.fenv *= filter_fall;
            let g = (PI * cutoff / rate).tan();
            let y = Stage::new(g, SQRT_2).run(x, &mut self.ic1, &mut self.ic2);
            let y = Stage::new(g, resonance_k).run(y, &mut self.ic3, &mut self.ic4);
            let y = (y * drive).tanh() * drive_norm * self.env * BASS_GAIN;
            frame[0] += y * gains.0;
            frame[1] += y * gains.1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::NoteStart;
    use super::*;
    use fader_core::{Channel, Instrument};

    const RATE: f32 = 48_000.0;

    fn bass(edit: impl FnOnce(&mut BassParams)) -> Channel {
        let mut channel = Channel::bass("Bass");
        if let Instrument::Bass(params) = &mut channel.instrument {
            edit(params);
        }
        channel
    }

    fn note(pitch: u8) -> NoteStart {
        NoteStart {
            deck: None,
            channel: 0,
            pitch,
            src: pitch,
            vel: 110,
            pan: 0.0,
            delay: 0,
            hold: None,
            live: true,
        }
    }

    fn play(channel: &Channel, pitch: u8, seconds: f32) -> Vec<f32> {
        let mut voice = Voice::idle();
        voice.start(&note(pitch), 1);
        let mut out = vec![0.0; (seconds * RATE) as usize * 2];
        for block in out.chunks_mut(512) {
            voice.render(channel, None, RATE, 1.0, block);
        }
        out.iter().step_by(2).copied().collect()
    }

    /// The pitch of a harmonic sound by autocorrelation, after the first dip.
    fn pitch(samples: &[f32]) -> f32 {
        let corr = |lag: usize| -> f32 {
            samples[..samples.len() - lag]
                .iter()
                .zip(&samples[lag..])
                .map(|(a, b)| a * b)
                .sum()
        };
        let first_dip = (1..2_000).find(|&l| corr(l) < 0.0).expect("a dip");
        let best = (first_dip..2_000).map(corr).fold(f32::MIN, f32::max);
        let lag = (first_dip..2_000)
            .find(|&l| corr(l) >= best * 0.9 && corr(l) >= corr(l + 1))
            .expect("a period");
        RATE / lag as f32
    }

    /// High-frequency share: energy of the differences over the energy.
    fn brightness(samples: &[f32]) -> f32 {
        let diff: f32 = samples.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
        let energy: f32 = samples.iter().map(|s| s * s).sum();
        diff / energy.max(1e-12)
    }

    #[test]
    fn a_bass_note_sounds_at_its_pitch_and_stays_in_range() {
        let audio = play(&Channel::bass("Bass"), 45, 0.6);
        assert!(audio.iter().all(|s| s.is_finite() && s.abs() < 1.0));
        let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.1, "too quiet: {peak}");
        let measured = pitch(&audio[(0.3 * RATE) as usize..(0.4 * RATE) as usize]);
        assert!((measured / 110.0 - 1.0).abs() < 0.03, "{measured} Hz");
    }

    #[test]
    fn the_filter_envelope_makes_the_attack_brighter_than_the_tail() {
        let channel = bass(|p| {
            p.sub = 0.0;
            p.env_amount = 5.0;
            p.env_decay = 0.08;
        });
        let audio = play(&channel, 40, 0.6);
        let early = brightness(&audio[200..2_400]);
        let late = brightness(&audio[(0.45 * RATE) as usize..(0.55 * RATE) as usize]);
        assert!(early > late * 3.0, "early {early}, late {late}");
    }

    #[test]
    fn more_drive_makes_a_squarer_sound() {
        let crest = |drive: f32| {
            let audio = play(&bass(|p| p.drive = drive), 40, 0.4);
            let tail = &audio[(0.2 * RATE) as usize..];
            let peak = tail.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let rms = (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt();
            rms / peak
        };
        assert!(crest(1.0) > crest(0.0) * 1.1);
    }

    #[test]
    fn legato_glides_the_held_note_without_restarting_it() {
        let channel = Channel::bass("Bass");
        let mut voice = Voice::idle();
        voice.start(&note(40), 1);
        let mut out = vec![0.0; 4_800];
        voice.render(&channel, None, RATE, 1.0, &mut out);
        let env_before = voice.env;
        assert!(voice.held_after(0));
        voice.legato(&note(47), 480, 2);
        assert_eq!(voice.slide_target(), 7.0);
        assert_eq!(voice.src, 47);
        voice.render(&channel, None, RATE, 1.0, &mut out);
        assert!(voice.env > env_before * 0.5, "the envelope restarted");
    }

    #[test]
    fn a_note_that_has_not_started_yet_does_not_take_an_earlier_one() {
        let mut voice = Voice::idle();
        let mut later = note(40);
        later.delay = 200;
        later.hold = Some(100);
        voice.start(&later, 1);
        assert!(!voice.held_after(50), "it only sounds from frame 200");
        assert!(voice.held_after(250));
        assert!(!voice.held_after(300));
    }

    #[test]
    fn a_note_that_ends_before_the_next_one_starts_is_not_held() {
        let mut voice = Voice::idle();
        let mut first = note(40);
        first.hold = Some(100);
        voice.start(&first, 1);
        assert!(voice.held_after(50));
        assert!(!voice.held_after(100));
    }
}

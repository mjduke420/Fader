//! One playing note: either a sample being read back or a synth voice.

use crate::sample::Sample;
use fader_core::{Channel, Instrument, SamplerParams, SynthParams, Wave};
use std::f32::consts::PI;

/// Release time of a sampler note that is not a one-shot, in seconds.
const SAMPLER_RELEASE: f32 = 0.05;
/// Headroom so several synth voices do not clip the bus.
const SYNTH_GAIN: f32 = 0.3;

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Attack,
    Decay,
    Release,
}

#[derive(Clone, Copy)]
pub struct Voice {
    pub active: bool,
    pub channel: usize,
    pub pitch: u8,
    /// The key that started a live note, used to match its note-off.
    pub src: u8,
    pub live: bool,
    pub released: bool,
    /// Start order, for stealing the oldest voice.
    pub age: u64,
    gain: f32,
    /// Frames to wait before sounding (sample-accurate starts inside a block).
    delay: u32,
    /// Frames until release; `None` while a live key is held.
    hold: Option<u32>,
    pos: f64,
    phase: [f32; 3],
    env: f32,
    stage: Stage,
    ic1: f32,
    ic2: f32,
    rng: u32,
}

/// What starts a voice.
pub struct NoteStart {
    pub channel: usize,
    pub pitch: u8,
    pub src: u8,
    pub vel: u8,
    pub delay: u32,
    pub hold: Option<u32>,
    pub live: bool,
}

/// Constant-power pan, unity gain at the centre.
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * PI / 4.0;
    (
        angle.cos() * std::f32::consts::SQRT_2,
        angle.sin() * std::f32::consts::SQRT_2,
    )
}

impl Voice {
    pub const fn idle() -> Self {
        Self {
            active: false,
            channel: 0,
            pitch: 0,
            src: 0,
            live: false,
            released: false,
            age: 0,
            gain: 0.0,
            delay: 0,
            hold: None,
            pos: 0.0,
            phase: [0.0; 3],
            env: 0.0,
            stage: Stage::Attack,
            ic1: 0.0,
            ic2: 0.0,
            rng: 1,
        }
    }

    pub fn start(&mut self, note: &NoteStart, age: u64) {
        let seed = (age as u32).wrapping_mul(2_654_435_761).max(1);
        *self = Self {
            active: true,
            channel: note.channel,
            pitch: note.pitch,
            src: note.src,
            live: note.live,
            released: false,
            age,
            gain: (note.vel as f32 / 127.0).powf(1.5),
            delay: note.delay,
            hold: note.hold,
            pos: 0.0,
            // Spread the starting phases so stacked oscillators do not cancel.
            phase: [0.0, (seed % 97) as f32 / 97.0, (seed % 89) as f32 / 89.0],
            env: 0.0,
            stage: Stage::Attack,
            ic1: 0.0,
            ic2: 0.0,
            rng: seed,
        };
    }

    /// Adds this voice's next `out.len() / 2` frames to `out` (interleaved stereo).
    pub fn render(
        &mut self,
        channel: &Channel,
        sample: Option<&Sample>,
        rate: f32,
        pitch_ratio: f32,
        out: &mut [f32],
    ) {
        let volume = if channel.mute {
            0.0
        } else {
            channel.volume * self.gain
        };
        let (left, right) = pan_gains(channel.pan);
        let gains = (volume * left, volume * right);
        match (&channel.instrument, sample) {
            (Instrument::Sampler(params), Some(sample)) => {
                self.render_sampler(params, sample, rate / pitch_ratio, gains, out)
            }
            (Instrument::Sampler(_), None) => self.active = false,
            (Instrument::Synth(params), _) => {
                self.render_synth(params, rate, pitch_ratio, gains, out)
            }
        }
    }

    /// Counts down the start delay and the hold time. False while still waiting.
    #[inline]
    fn gate(&mut self) -> bool {
        if self.delay > 0 {
            self.delay -= 1;
            return false;
        }
        match self.hold {
            Some(0) => {
                self.released = true;
                self.hold = None;
            }
            Some(frames) => self.hold = Some(frames - 1),
            None => {}
        }
        true
    }

    fn render_sampler(
        &mut self,
        p: &SamplerParams,
        s: &Sample,
        rate: f32,
        gains: (f32, f32),
        out: &mut [f32],
    ) {
        let frames = s.frames();
        let semitones = self.pitch as f64 - p.root as f64;
        let step = (s.rate as f64 / rate as f64) * 2f64.powf(semitones / 12.0);
        let release = (-1.0 / (SAMPLER_RELEASE * rate)).exp();
        if self.env == 0.0 {
            self.env = 1.0;
        }
        for frame in out.chunks_exact_mut(2) {
            if !self.gate() {
                continue;
            }
            let index = self.pos as usize;
            if index + 1 >= frames {
                self.active = false;
                return;
            }
            if self.released && !p.one_shot {
                self.env *= release;
                if self.env < 1e-3 {
                    self.active = false;
                    return;
                }
            }
            let t = (self.pos - index as f64) as f32;
            let l = s.data[index * 2] + (s.data[index * 2 + 2] - s.data[index * 2]) * t;
            let r = s.data[index * 2 + 1] + (s.data[index * 2 + 3] - s.data[index * 2 + 1]) * t;
            frame[0] += l * gains.0 * self.env;
            frame[1] += r * gains.1 * self.env;
            self.pos += step;
        }
    }

    fn render_synth(
        &mut self,
        p: &SynthParams,
        rate: f32,
        pitch_ratio: f32,
        gains: (f32, f32),
        out: &mut [f32],
    ) {
        let attack = 1.0 / (p.attack.max(0.001) * rate);
        let decay = 1.0 - (-1.0 / (p.decay.max(0.001) * rate)).exp();
        let release = 1.0 - (-1.0 / (p.release.max(0.001) * rate)).exp();
        let mut incs = [0.0f32; 3];
        for (inc, osc) in incs.iter_mut().zip(&p.osc) {
            let note = self.pitch as f32 + osc.coarse as f32 + osc.fine / 100.0;
            *inc = (440.0 * 2f32.powf((note - 69.0) / 12.0) * pitch_ratio / rate).min(0.49);
        }
        // Trapezoidal state-variable low-pass (stable at any cutoff).
        let g = (PI * p.cutoff.clamp(20.0, rate * 0.45) / rate).tan();
        let k = 2.0 - 1.9 * p.resonance.clamp(0.0, 1.0);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        for frame in out.chunks_exact_mut(2) {
            if !self.gate() {
                continue;
            }
            if self.released {
                self.stage = Stage::Release;
            }
            match self.stage {
                Stage::Attack => {
                    self.env += attack;
                    if self.env >= 1.0 {
                        self.env = 1.0;
                        self.stage = Stage::Decay;
                    }
                }
                Stage::Decay => self.env += (p.sustain - self.env) * decay,
                Stage::Release => {
                    self.env -= self.env * release;
                    if self.env < 1e-4 {
                        self.active = false;
                        return;
                    }
                }
            }
            let mut x = 0.0;
            for i in 0..3 {
                let osc = &p.osc[i];
                if osc.level > 0.0 {
                    x += osc.level * oscillator(osc.wave, self.phase[i], incs[i], &mut self.rng);
                }
                self.phase[i] += incs[i];
                if self.phase[i] >= 1.0 {
                    self.phase[i] -= 1.0;
                }
            }
            let v3 = x - self.ic2;
            let v1 = a1 * self.ic1 + a2 * v3;
            let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
            self.ic1 = 2.0 * v1 - self.ic1;
            self.ic2 = 2.0 * v2 - self.ic2;
            let y = v2 * self.env * SYNTH_GAIN;
            frame[0] += y * gains.0;
            frame[1] += y * gains.1;
        }
    }
}

/// Band-limiting correction for a step discontinuity at phase 0.
#[inline]
fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        2.0 * x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + 2.0 * x + 1.0
    } else {
        0.0
    }
}

#[inline]
fn oscillator(wave: Wave, phase: f32, inc: f32, rng: &mut u32) -> f32 {
    match wave {
        Wave::Sine => (2.0 * PI * phase).sin(),
        Wave::Triangle => 4.0 * (phase - 0.5).abs() - 1.0,
        Wave::Saw => 2.0 * phase - 1.0 - poly_blep(phase, inc),
        Wave::Square => {
            let naive = if phase < 0.5 { 1.0 } else { -1.0 };
            naive + poly_blep(phase, inc) - poly_blep((phase + 0.5).fract(), inc)
        }
        Wave::Noise => {
            *rng ^= *rng << 13;
            *rng ^= *rng >> 17;
            *rng ^= *rng << 5;
            (*rng as f32 / u32::MAX as f32) * 2.0 - 1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pan_is_unity_at_centre_and_silent_on_the_far_side() {
        let (l, r) = pan_gains(0.0);
        assert!((l - 1.0).abs() < 1e-5 && (r - 1.0).abs() < 1e-5);
        let (l, r) = pan_gains(-1.0);
        assert!(l > 1.4 && r.abs() < 1e-5);
    }

    #[test]
    fn oscillators_stay_in_range() {
        let mut rng = 7;
        for wave in Wave::ALL {
            for i in 0..1000 {
                let v = oscillator(wave, i as f32 / 1000.0, 0.01, &mut rng);
                assert!(v.abs() <= 1.3, "{wave:?} gave {v}");
            }
        }
    }
}

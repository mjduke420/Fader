//! One playing note: either a sample being read back or a synth voice.

mod bass;
mod motion;
mod sampler;

use crate::sample::Sample;
use crate::svf::Svf;
use fader_core::{Channel, Instrument, SynthParams, Wave};
use motion::{Copies, Level, Motion, Moved, CONTROL_FRAMES, COPIES};
use std::f32::consts::PI;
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
    /// Live mode: the deck that played the note, if any.
    pub deck: Option<u8>,
    /// The deck filter's state for this note, two values per side.
    pub deck_filter: [f32; 4],
    pub released: bool,
    /// Start order, for stealing the oldest voice.
    pub age: u64,
    gain: f32,
    /// The note's own pan, added to its channel's.
    pan: f32,
    /// Semitones the note has been slid from its pitch, where the slide is
    /// heading, how fast in semitones a frame, and frames until it starts.
    bend: f32,
    bend_target: f32,
    bend_rate: f32,
    bend_wait: u32,
    /// Frames to wait before sounding (sample-accurate starts inside a block).
    delay: u32,
    /// Frames until release; `None` while a live key is held.
    hold: Option<u32>,
    pos: f64,
    /// The part of the sample it plays, in frames.
    span: (f64, f64),
    /// Where each oscillator is, for each copy unison plays.
    phase: [[f32; 3]; COPIES],
    env: f32,
    stage: Stage,
    /// Filter memory: left and right, then the bass synth's second stage.
    filter: [[f32; 2]; 4],
    /// The LFOs and pitch envelope.
    motion: Motion,
    /// The bass synth's filter envelope, 1 at the start falling to 0.
    fenv: f32,
    rng: u32,
    /// The sampler has set its start position and envelope.
    primed: bool,
    /// Frames of the block until another note cuts this one off.
    cut_in: Option<u32>,
    /// Fades from 1 to 0 once the note has been cut off.
    cut_level: f32,
    cutting: bool,
    /// Frames into the block that the note last began: its start, or a
    /// glide onto it. Read in the block it happens, for duckers.
    began: u32,
}

/// What starts a voice.
pub struct NoteStart {
    /// Live mode: the deck playing the note; `None` everywhere else.
    pub deck: Option<u8>,
    pub channel: usize,
    pub pitch: u8,
    pub src: u8,
    pub vel: u8,
    pub pan: f32,
    pub delay: u32,
    pub hold: Option<u32>,
    pub live: bool,
}

/// Where a note's oscillators start, spread so that stacked ones do not
/// cancel.
fn starting_phases(seed: u32, copy: usize) -> [f32; 3] {
    let [a, b] = [(seed % 97) as f32 / 97.0, (seed % 89) as f32 / 89.0];
    if copy == 0 {
        return [0.0, a, b];
    }
    // Steps of the golden ratio never land close together.
    let turn = copy as f32 * 0.618_034;
    [
        (turn + a).fract(),
        (turn + b).fract(),
        (turn + a + b).fract(),
    ]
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
            deck: None,
            deck_filter: [0.0; 4],
            released: false,
            age: 0,
            gain: 0.0,
            pan: 0.0,
            bend: 0.0,
            bend_target: 0.0,
            bend_rate: 0.0,
            bend_wait: 0,
            delay: 0,
            hold: None,
            pos: 0.0,
            span: (0.0, 0.0),
            phase: [[0.0; 3]; COPIES],
            env: 0.0,
            stage: Stage::Attack,
            filter: [[0.0; 2]; 4],
            motion: Motion::new(),
            fenv: 0.0,
            rng: 1,
            primed: false,
            cut_in: None,
            cut_level: 1.0,
            cutting: false,
            began: 0,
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
            deck: note.deck,
            deck_filter: [0.0; 4],
            released: false,
            age,
            gain: (note.vel as f32 / 127.0).powf(1.5),
            pan: note.pan,
            bend: 0.0,
            bend_target: 0.0,
            bend_rate: 0.0,
            bend_wait: 0,
            delay: note.delay,
            hold: note.hold,
            pos: 0.0,
            span: (0.0, 0.0),
            // Spread the starting phases so stacked oscillators do not cancel.
            phase: std::array::from_fn(|copy| starting_phases(seed, copy)),
            env: 0.0,
            stage: Stage::Attack,
            filter: [[0.0; 2]; 4],
            motion: Motion::new(),
            fenv: 1.0,
            rng: seed,
            primed: false,
            cut_in: None,
            cut_level: 1.0,
            cutting: false,
            began: note.delay,
        };
    }

    /// True if the note is sounding and still held `frames` from now, so a
    /// new note starting then overlaps it. A note still waiting for its own
    /// start counts only once it has begun.
    pub fn held_after(&self, frames: u32) -> bool {
        self.active
            && !self.released
            && self.delay <= frames
            && self
                .hold
                .is_none_or(|left| self.delay.saturating_add(left) > frames)
    }

    /// Frames into the block that the note began, or glided onto a new
    /// pitch, read in the block that happened.
    pub fn began(&self) -> u32 {
        self.began
    }

    /// True if the note has begun, or begins, by `frames` into the block.
    pub fn starts_by(&self, frames: u32) -> bool {
        self.delay <= frames
    }

    /// Cuts the note off with a quick fade, `frames` into the block (a cut
    /// group or a mono channel's next note).
    pub fn cut_after(&mut self, frames: u32) {
        // Starting on the very frame it is cut: it never sounds at all.
        if !self.primed && self.delay >= frames {
            self.active = false;
            return;
        }
        if !self.cutting {
            self.cut_in = Some(self.cut_in.map_or(frames, |at| at.min(frames)));
        }
    }

    /// Takes over a new note without restarting: the pitch glides to it over
    /// `glide` frames and the envelopes carry on, as on a mono synth.
    pub fn legato(&mut self, note: &NoteStart, glide: u32, age: u64) {
        let semitones = f32::from(note.pitch) - f32::from(self.pitch);
        self.slide_by(semitones, note.delay, glide.max(1));
        // Hold counts down only once the voice's own start delay has passed.
        let wait = note.delay.saturating_sub(self.delay);
        self.hold = note.hold.map(|frames| frames.saturating_add(wait));
        self.src = note.src;
        self.live = note.live;
        self.age = age;
        self.began = note.delay;
        self.gain = (note.vel as f32 / 127.0).powf(1.5);
    }

    /// Glides the note to `semitones` away from its own pitch over `frames`
    /// frames, starting after `delay` frames, and leaves it there.
    pub fn slide_by(&mut self, semitones: f32, delay: u32, frames: u32) {
        self.bend_target = semitones;
        self.bend_rate = (self.bend_target - self.bend).abs() / frames.max(1) as f32;
        self.bend_wait = delay;
    }

    /// Semitones from its own pitch that the note is sliding to.
    #[cfg(test)]
    pub fn slide_target(&self) -> f32 {
        self.bend_target
    }

    /// Moves a slide on by `frames` frames; returns the pitch ratio it gives.
    fn advance_slide(&mut self, frames: u32) -> f32 {
        let moving = frames.saturating_sub(self.bend_wait);
        self.bend_wait = self.bend_wait.saturating_sub(frames);
        let step = self.bend_rate * moving as f32;
        self.bend += (self.bend_target - self.bend).clamp(-step, step);
        2f32.powf(self.bend / 12.0)
    }

    /// Adds this voice's next `out.len() / 2` frames to `out` (interleaved stereo).
    pub fn render(
        &mut self,
        channel: &Channel,
        sample: Option<&Sample>,
        rate: f32,
        bpm: f32,
        pitch_ratio: f32,
        out: &mut [f32],
    ) {
        let volume = if channel.mute {
            0.0
        } else {
            channel.volume * self.gain
        };
        let pan = channel.pan + self.pan;
        let pitch_ratio = pitch_ratio * self.advance_slide((out.len() / 2) as u32);
        let Some(mods) = motion::mods(channel) else {
            let (left, right) = pan_gains(pan);
            let still = Moved {
                pitch_ratio,
                cutoff_ratio: 1.0,
                level: Level::steady((volume * left, volume * right)),
            };
            return self.render_stretch(channel, sample, rate, still, out);
        };
        for part in out.chunks_mut(CONTROL_FRAMES * 2) {
            if !self.active {
                return;
            }
            let mut moved = self.advance_motion(mods, (rate, bpm), part.len() / 2, volume, pan);
            moved.pitch_ratio *= pitch_ratio;
            self.render_stretch(channel, sample, rate, moved, part);
        }
    }

    /// A stretch short enough that pitch and cutoff can hold still in it.
    fn render_stretch(
        &mut self,
        channel: &Channel,
        sample: Option<&Sample>,
        rate: f32,
        moved: Moved,
        out: &mut [f32],
    ) {
        match (&channel.instrument, sample) {
            (Instrument::Sampler(params), Some(sample)) => {
                self.render_sampler(params, sample, rate / moved.pitch_ratio, moved.level, out)
            }
            (Instrument::Sampler(_), None) => self.active = false,
            (Instrument::Synth(params), _) => self.render_synth(params, rate, moved, out),
            (Instrument::Bass(params), _) => self.render_bass(params, rate, moved, out),
            // Plugins sound their own notes; see `step_plugin`.
            (Instrument::Plugin(_), _) => {}
        }
    }

    /// How hard the note was played, 0 to 1.
    pub fn velocity(&self) -> f32 {
        self.gain.powf(1.0 / 1.5)
    }

    /// True once the plugin playing this note has been told of it.
    pub fn plugin_sounding(&self) -> bool {
        self.primed
    }

    /// Moves a plugin's note on by `frames`; returns how far into them it
    /// starts and ends, if it does. The plugin fades it out, so the voice is
    /// done as soon as the note ends.
    pub fn step_plugin(&mut self, frames: u32) -> (Option<u32>, Option<u32>) {
        let (mut on, mut from) = (None, 0);
        if self.primed {
            if self.released {
                self.active = false;
                return (None, Some(0));
            }
        } else {
            if self.delay >= frames {
                self.delay -= frames;
                return (None, None);
            }
            from = std::mem::take(&mut self.delay);
            on = Some(from);
            self.primed = true;
            if self.released {
                // Let go before it began: still a short note, not silence.
                return (on, None);
            }
        }
        match self.hold {
            Some(left) if from + left.max(1) < frames => {
                self.active = false;
                (on, Some(from + left.max(1)))
            }
            Some(left) => {
                self.hold = Some(left.saturating_sub(frames - from));
                (on, None)
            }
            None => (on, None),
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

    fn render_synth(&mut self, p: &SynthParams, rate: f32, moved: Moved, out: &mut [f32]) {
        let attack = 1.0 / (p.attack.max(0.001) * rate);
        let decay = 1.0 - (-1.0 / (p.decay.max(0.001) * rate)).exp();
        let release = 1.0 - (-1.0 / (p.release.max(0.001) * rate)).exp();
        let copies = Copies::new(&p.unison);
        let mut incs = [[0.0f32; 3]; COPIES];
        for (incs, ratio) in incs.iter_mut().zip(copies.ratio).take(copies.count) {
            for (inc, osc) in incs.iter_mut().zip(&p.osc) {
                let note = self.pitch as f32 + osc.coarse as f32 + osc.fine / 100.0;
                let hz = 440.0 * 2f32.powf((note - 69.0) / 12.0) * moved.pitch_ratio;
                *inc = (hz * ratio / rate).min(0.49);
            }
        }
        let cutoff = p.cutoff * moved.cutoff_ratio;
        let g = (PI * cutoff.clamp(20.0, rate * 0.45) / rate).tan();
        let k = 2.0 - 1.9 * p.resonance.clamp(0.0, 1.0);
        let filter = Svf::new(p.filter, g, k);
        let mut level = moved.level;
        for frame in out.chunks_exact_mut(2) {
            level.advance();
            if !self.gate() {
                continue;
            }
            if !self.step_envelope(attack, decay, p.sustain, release) {
                return;
            }
            let (mut left, mut right) = (0.0, 0.0);
            for (copy, incs) in incs.iter().enumerate().take(copies.count) {
                let mut x = 0.0;
                for ((osc, &inc), phase) in p.osc.iter().zip(incs).zip(&mut self.phase[copy]) {
                    if osc.level > 0.0 {
                        x += osc.level * oscillator(osc.wave, *phase, inc, &mut self.rng);
                    }
                    *phase += inc;
                    if *phase >= 1.0 {
                        *phase -= 1.0;
                    }
                }
                left += x * copies.left[copy];
                right += x * copies.right[copy];
            }
            // In this order, projects from before unison render bit for bit.
            let env = self.env;
            let left = filter.run(left, &mut self.filter[0]) * env * SYNTH_GAIN;
            let right = if copies.wide {
                filter.run(right, &mut self.filter[1]) * env * SYNTH_GAIN
            } else {
                left
            };
            frame[0] += left * level.now.0;
            frame[1] += right * level.now.1;
        }
    }
}

impl Voice {
    /// Moves the amplitude envelope on one frame. `attack` is the rise per
    /// frame; `decay` and `release` are the fraction of the way to go per
    /// frame. False once the note has died away.
    #[inline]
    fn step_envelope(&mut self, attack: f32, decay: f32, sustain: f32, release: f32) -> bool {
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
            Stage::Decay => self.env += (sustain - self.env) * decay,
            Stage::Release => {
                self.env -= self.env * release;
                if self.env < 1e-4 {
                    self.active = false;
                    return false;
                }
            }
        }
        true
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
pub fn oscillator(wave: Wave, phase: f32, inc: f32, rng: &mut u32) -> f32 {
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

    #[test]
    fn a_slide_glides_to_the_new_pitch_and_stays_there() {
        let channel = Channel::synth("Lead");
        let mut voice = Voice::idle();
        let note = NoteStart {
            deck: None,
            channel: 0,
            pitch: 60,
            src: 60,
            vel: 100,
            pan: 0.0,
            delay: 0,
            hold: None,
            live: false,
        };
        voice.start(&note, 1);
        voice.slide_by(12.0, 100, 1_000);
        let mut out = [0.0; 200];
        voice.render(&channel, None, 48_000.0, 120.0, 1.0, &mut out);
        assert_eq!(voice.bend, 0.0, "the slide has not started yet");
        for _ in 0..5 {
            voice.render(&channel, None, 48_000.0, 120.0, 1.0, &mut out);
        }
        assert!(
            voice.bend > 5.0 && voice.bend < 7.0,
            "halfway: {}",
            voice.bend
        );
        for _ in 0..10 {
            voice.render(&channel, None, 48_000.0, 120.0, 1.0, &mut out);
        }
        assert_eq!(voice.bend, 12.0);
    }
}

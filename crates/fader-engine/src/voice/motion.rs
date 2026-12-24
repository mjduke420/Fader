//! What moves while a note plays: its LFOs, its pitch envelope, and the
//! copies unison makes of its oscillators.

use super::{pan_gains, Voice};
use fader_core::{
    Channel, Instrument, Lfo, LfoTarget, Mods, Unison, LFO_CUTOFF_OCTAVES, LFO_PITCH_SEMITONES,
    MAX_UNISON,
};

pub(super) const COPIES: usize = MAX_UNISON as usize;
/// Frames between looks at the LFOs and pitch envelope.
pub(super) const CONTROL_FRAMES: usize = 16;
/// Seconds an LFO takes to follow a jump, so square ones do not click.
const SETTLE: f32 = 0.0015;
/// How steeply the pitch envelope falls: it is this many time constants
/// down, under 1% left, after its time.
const PITCH_FALL: f32 = 5.0;

/// Where a note's LFOs and pitch envelope have got to.
#[derive(Clone, Copy)]
pub(super) struct Motion {
    phase: [f32; 2],
    /// This cycle's random level, for the random shape.
    random: [f32; 2],
    level: [f32; 2],
    /// The pitch envelope, 1 at the start falling to 0.
    pitch: f32,
    /// Gains of the left and right side at the end of the last stretch.
    gains: (f32, f32),
    started: bool,
}

impl Motion {
    pub(super) const fn new() -> Self {
        Self {
            phase: [0.0; 2],
            random: [0.0; 2],
            level: [0.0; 2],
            pitch: 1.0,
            gains: (0.0, 0.0),
            started: false,
        }
    }
}

/// The gains of a note over a stretch, moving evenly from frame to frame.
#[derive(Clone, Copy)]
pub(super) struct Level {
    pub now: (f32, f32),
    step: (f32, f32),
}

impl Level {
    pub fn steady(gains: (f32, f32)) -> Self {
        Self {
            now: gains,
            step: (0.0, 0.0),
        }
    }

    fn between(from: (f32, f32), to: (f32, f32), frames: usize) -> Self {
        let frames = frames.max(1) as f32;
        Self {
            now: from,
            step: ((to.0 - from.0) / frames, (to.1 - from.1) / frames),
        }
    }

    #[inline]
    pub fn advance(&mut self) {
        self.now.0 += self.step.0;
        self.now.1 += self.step.1;
    }
}

/// What the LFOs and envelope do to a stretch of a note.
pub(super) struct Moved {
    pub pitch_ratio: f32,
    pub cutoff_ratio: f32,
    pub level: Level,
}

/// The moving parts of a channel's sound, if any are turned up.
pub(super) fn mods(channel: &Channel) -> Option<&Mods> {
    let mods = match &channel.instrument {
        Instrument::Synth(p) => &p.mods,
        Instrument::Bass(p) => &p.mods,
        Instrument::Sampler(p) => &p.mods,
        Instrument::Plugin(_) => return None,
    };
    (!mods.at_rest()).then_some(mods)
}

impl Voice {
    /// Moves the LFOs and pitch envelope on by `frames`, and works out what
    /// they do meanwhile. `volume` and `pan` are the note's own.
    pub(super) fn advance_motion(
        &mut self,
        mods: &Mods,
        (rate, bpm): (f32, f32),
        frames: usize,
        volume: f32,
        pan: f32,
    ) -> Moved {
        let (mut semitones, mut octaves, mut shift) = (0.0, 0.0, 0.0);
        let mut swell = 1.0;
        let first = !std::mem::replace(&mut self.motion.started, true);
        // They start with the note, not while it waits for its time.
        let playing = frames.saturating_sub(self.delay as usize) as f32;
        let settle = 1.0 - (-(frames as f32) / (SETTLE * rate)).exp();
        for (index, lfo) in [&mods.lfo1, &mods.lfo2].into_iter().enumerate() {
            if first {
                self.motion.random[index] = self.random_level();
            }
            let level = self.step_lfo(index, lfo, if first { 1.0 } else { settle });
            self.motion.phase[index] += lfo.speed(bpm) / rate * playing;
            if self.motion.phase[index] >= 1.0 {
                self.motion.phase[index] = self.motion.phase[index].fract();
                self.motion.random[index] = self.random_level();
            }
            if lfo.depth <= 0.0 {
                continue;
            }
            match lfo.target {
                LfoTarget::Cutoff => octaves += level * lfo.depth * LFO_CUTOFF_OCTAVES,
                // Squared, so gentle vibrato has room on the knob.
                LfoTarget::Pitch => {
                    semitones += level * lfo.depth * lfo.depth * LFO_PITCH_SEMITONES;
                }
                LfoTarget::Volume => swell *= 1.0 - lfo.depth * (1.0 - level) / 2.0,
                LfoTarget::Pan => shift += level * lfo.depth,
            }
        }
        let env = &mods.pitch_env;
        semitones += env.amount * self.motion.pitch;
        self.motion.pitch *= (-PITCH_FALL * playing / (env.time.max(0.001) * rate)).exp();

        let (left, right) = pan_gains(pan + shift);
        let to = (volume * swell * left, volume * swell * right);
        let from = if first { to } else { self.motion.gains };
        self.motion.gains = to;
        Moved {
            pitch_ratio: 2f32.powf(semitones / 12.0),
            cutoff_ratio: 2f32.powf(octaves),
            level: Level::between(from, to, frames),
        }
    }

    fn step_lfo(&mut self, index: usize, lfo: &Lfo, settle: f32) -> f32 {
        let motion = &mut self.motion;
        let target = lfo.shape.level(motion.phase[index], motion.random[index]);
        motion.level[index] += (target - motion.level[index]) * settle;
        motion.level[index]
    }

    fn random_level(&mut self) -> f32 {
        super::oscillator(fader_core::Wave::Noise, 0.0, 0.0, &mut self.rng)
    }
}

/// The copies unison plays: how each is tuned, and its level on each side.
pub(super) struct Copies {
    pub count: usize,
    pub ratio: [f32; COPIES],
    pub left: [f32; COPIES],
    pub right: [f32; COPIES],
    /// The two sides differ, so each needs a filter of its own.
    pub wide: bool,
}

impl Copies {
    pub fn new(unison: &Unison) -> Self {
        let count = usize::from(unison.voices).clamp(1, COPIES);
        let mut copies = Self {
            count,
            ratio: [1.0; COPIES],
            left: [1.0; COPIES],
            right: [1.0; COPIES],
            wide: count > 1 && unison.spread > 0.0,
        };
        if count == 1 {
            return copies;
        }
        // Detuned copies add up like noise, not like one louder sound.
        let share = 1.0 / (count as f32).sqrt();
        for index in 0..count {
            let place = 2.0 * index as f32 / (count - 1) as f32 - 1.0;
            copies.ratio[index] = 2f32.powf(place * unison.detune / 1200.0);
            // Neighbours in pitch go to opposite sides, so neither side
            // sounds sharp or flat.
            let side = if index % 2 == 0 { 1.0 } else { -1.0 };
            let (left, right) = pan_gains(place.abs() * side * unison.spread);
            copies.left[index] = left * share;
            copies.right[index] = right * share;
        }
        copies
    }
}

#[cfg(test)]
mod tests {
    use super::super::NoteStart;
    use super::*;
    use fader_core::{FilterKind, LfoShape, Wave};

    const RATE: f32 = 48_000.0;

    fn play(channel: &Channel, pitch: u8, seconds: f32) -> Vec<f32> {
        let mut voice = Voice::idle();
        voice.start(
            &NoteStart {
                deck: None,
                channel: 0,
                pitch,
                src: pitch,
                vel: 127,
                pan: 0.0,
                delay: 0,
                hold: None,
                live: true,
            },
            1,
        );
        let mut out = vec![0.0; (seconds * RATE) as usize * 2];
        for block in out.chunks_mut(128) {
            voice.render(channel, None, RATE, 120.0, 1.0, block);
        }
        out
    }

    fn side(audio: &[f32], side: usize) -> Vec<f32> {
        audio.iter().skip(side).step_by(2).copied().collect()
    }

    /// A plain sine that holds its level, with these moving parts.
    fn sine(edit: impl FnOnce(&mut Mods)) -> Channel {
        let mut channel = Channel::synth("Sine");
        if let Instrument::Synth(p) = &mut channel.instrument {
            p.osc[0].wave = Wave::Sine;
            p.osc[1].level = 0.0;
            p.osc[2].level = 0.0;
            p.attack = 0.001;
            p.sustain = 1.0;
            p.cutoff = 18_000.0;
            edit(&mut p.mods);
        }
        channel
    }

    fn rms(audio: &[f32]) -> f32 {
        (audio.iter().map(|s| s * s).sum::<f32>() / audio.len() as f32).sqrt()
    }

    /// Upward crossings of zero a second.
    fn pitch(audio: &[f32]) -> f32 {
        let count = audio.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0);
        count.count() as f32 * RATE / audio.len() as f32
    }

    #[test]
    fn a_square_volume_lfo_gates_the_note_in_time_without_clicks() {
        let channel = sine(|m| {
            m.lfo1.shape = LfoShape::Square;
            m.lfo1.target = LfoTarget::Volume;
            m.lfo1.depth = 1.0;
        });
        // An eighth at 120 bpm is a quarter second: open for half of it.
        let audio = side(&play(&channel, 69, 1.0), 0);
        for cycle in 0..4 {
            let at = |s: f32| ((cycle as f32 * 0.25 + s) * RATE) as usize;
            assert!(rms(&audio[at(0.02)..at(0.12)]) > 0.1, "open in {cycle}");
            assert!(rms(&audio[at(0.14)..at(0.245)]) < 1e-3, "shut in {cycle}");
        }
        let steepest = audio.windows(2).map(|w| (w[1] - w[0]).abs());
        let steepest = steepest.fold(0.0f32, f32::max);
        assert!(steepest < 0.03, "a jump of {steepest} would click");
    }

    #[test]
    fn a_pitch_lfo_swings_both_ways_around_the_note() {
        let channel = sine(|m| {
            m.lfo1.shape = LfoShape::Square;
            m.lfo1.target = LfoTarget::Pitch;
            // Half depth, squared, is a quarter of twelve semitones.
            m.lfo1.depth = 0.5;
            m.lfo1.division = 5;
        });
        let audio = side(&play(&channel, 69, 0.5), 0);
        let (up, down) = (pitch(&audio[2_000..11_000]), pitch(&audio[14_000..23_000]));
        assert!((up / 523.25 - 1.0).abs() < 0.02, "{up} Hz up");
        assert!((down / 369.99 - 1.0).abs() < 0.02, "{down} Hz down");
    }

    #[test]
    fn a_cutoff_lfo_opens_and_shuts_the_filter() {
        let mut channel = sine(|m| {
            m.lfo1.shape = LfoShape::Square;
            m.lfo1.depth = 0.5;
        });
        if let Instrument::Synth(p) = &mut channel.instrument {
            p.osc[0].wave = Wave::Saw;
            p.cutoff = 800.0;
        }
        let audio = side(&play(&channel, 57, 0.25), 0);
        let bright = |a: &[f32]| rms(&a.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>());
        let (open, shut) = (bright(&audio[1_000..5_500]), bright(&audio[7_000..11_500]));
        assert!(open > shut * 4.0, "open {open}, shut {shut}");
    }

    #[test]
    fn a_pan_lfo_moves_the_note_from_side_to_side() {
        let channel = sine(|m| {
            m.lfo1.target = LfoTarget::Pan;
            m.lfo1.depth = 1.0;
        });
        let audio = play(&channel, 69, 0.25);
        let (left, right) = (side(&audio, 0), side(&audio, 1));
        // A quarter and three quarters of the way through a cycle.
        let around = |a: &[f32], s: f32| rms(&a[((s - 0.01) * RATE) as usize..][..960]);
        assert!(around(&right, 0.0625) > around(&left, 0.0625) * 5.0);
        assert!(around(&left, 0.1875) > around(&right, 0.1875) * 5.0);
    }

    #[test]
    fn the_pitch_envelope_drops_onto_the_note() {
        let channel = sine(|m| {
            m.pitch_env.amount = 24.0;
            m.pitch_env.time = 0.1;
        });
        let audio = side(&play(&channel, 57, 0.6), 0);
        let (early, late) = (pitch(&audio[..720]), pitch(&audio[9_600..]));
        assert!(early > 500.0, "starts high: {early} Hz");
        assert!(
            (late / 220.0 - 1.0).abs() < 0.01,
            "lands on the note: {late}"
        );
    }

    #[test]
    fn the_envelope_waits_for_the_note_to_start() {
        let channel = sine(|m| m.pitch_env.amount = 24.0);
        let mut voice = Voice::idle();
        voice.start(
            &NoteStart {
                deck: None,
                channel: 0,
                pitch: 57,
                src: 57,
                vel: 127,
                pan: 0.0,
                delay: 6_400,
                hold: None,
                live: true,
            },
            1,
        );
        let mut out = [0.0; 128];
        for _ in 0..100 {
            voice.render(&channel, None, RATE, 120.0, 1.0, &mut out);
        }
        assert_eq!(voice.motion.pitch, 1.0);
        voice.render(&channel, None, RATE, 120.0, 1.0, &mut out);
        assert!(voice.motion.pitch < 1.0);
    }

    #[test]
    fn unison_is_wide_detuned_and_about_as_loud() {
        let mut channel = sine(|_| {});
        let single = play(&channel, 69, 1.0);
        if let Instrument::Synth(p) = &mut channel.instrument {
            p.unison = Unison {
                voices: 7,
                detune: 20.0,
                spread: 1.0,
            };
        }
        let many = play(&channel, 69, 1.0);
        let ratio = rms(&many) / rms(&single);
        assert!((0.6..1.6).contains(&ratio), "{ratio} times as loud");
        let (left, right) = (side(&many, 0), side(&many, 1));
        let apart: Vec<f32> = left.iter().zip(&right).map(|(l, r)| l - r).collect();
        assert!(rms(&apart) > rms(&left) * 0.3, "the sides differ");
        let balance = rms(&left) / rms(&right);
        assert!((0.7..1.4).contains(&balance), "balance {balance}");
    }

    #[test]
    fn the_bass_and_every_filter_kind_stay_in_range() {
        for (name, _) in fader_core::presets::bass_presets() {
            for kind in FilterKind::ALL {
                let mut channel = fader_core::presets::bass_channel(name).unwrap();
                if let Instrument::Bass(p) = &mut channel.instrument {
                    p.filter = kind;
                }
                let audio = play(&channel, 40, 0.5);
                let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                assert!(peak.is_finite() && peak < 1.5, "{name} {kind:?}: {peak}");
                assert!(kind != FilterKind::Low || peak > 0.1, "{name}: {peak}");
            }
        }
        for (name, _) in fader_core::presets::synth_presets() {
            let channel = fader_core::presets::synth_channel(name).unwrap();
            let audio = play(&channel, 64, 0.8);
            let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((0.05..1.2).contains(&peak), "{name}: {peak}");
        }
    }
}

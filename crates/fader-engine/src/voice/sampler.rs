//! The sampler voice: reads a sample back at the note's pitch (plus the
//! channel's tuning), forwards or reversed, from a start point, through a
//! fade-in, an optional decay and a release, and a quick fade when cut off.

use super::motion::Level;
use super::{Stage, Voice};
use crate::sample::Sample;
use fader_core::SamplerParams;

/// Seconds a cut-off note takes to fade out, short enough to sound like a
/// stop and long enough not to click.
const CUT_FADE: f32 = 0.004;
/// The level a decay reaches after its time: -60 dB.
const DECAY_FLOOR: f32 = 0.001;
/// A note quieter than this has finished.
const SILENT: f32 = 1e-4;

impl Voice {
    /// `rate` is the output rate divided by any pitch bend, so a bent note
    /// reads the sample faster or slower.
    pub(super) fn render_sampler(
        &mut self,
        p: &SamplerParams,
        s: &Sample,
        rate: f32,
        mut gains: Level,
        out: &mut [f32],
    ) {
        let frames = s.frames();
        if frames < 2 {
            self.active = false;
            return;
        }
        // Interpolation reads one frame ahead, so the last frame is the end.
        let last = (frames - 1) as f64;
        if !self.primed {
            self.prime(p, last);
            if !self.active {
                return;
            }
        }
        // A slice's key says which one it is, not how high to play it.
        let key = if p.slices.is_empty() {
            f64::from(self.pitch) - f64::from(p.root)
        } else {
            0.0
        };
        let (low, high) = self.span;
        let sliced = high < last;
        let semitones = key + f64::from(p.tune);
        let speed = (f64::from(s.rate) / f64::from(rate)) * 2f64.powf(semitones / 12.0);
        let step = if p.reverse { -speed } else { speed };
        let attack = 1.0 / (p.attack.max(1e-4) * rate);
        let decay = if p.decay > 0.0 {
            (DECAY_FLOOR.ln() / (p.decay * rate)).exp()
        } else {
            1.0
        };
        let release = (-1.0 / (p.release.max(0.001) * rate)).exp();
        let cut = 1.0 / (CUT_FADE * rate);
        for frame in out.chunks_exact_mut(2) {
            self.count_down_cut();
            gains.advance();
            if !self.gate() {
                continue;
            }
            if self.pos < low || self.pos >= high {
                self.active = false;
                return;
            }
            if !self.step_sampler_envelope(p.one_shot, attack, decay, release, cut) {
                return;
            }
            let index = self.pos as usize;
            let t = (self.pos - index as f64) as f32;
            let d = &s.data;
            let l = d[index * 2] + (d[index * 2 + 2] - d[index * 2]) * t;
            let r = d[index * 2 + 1] + (d[index * 2 + 3] - d[index * 2 + 1]) * t;
            let mut level = self.env * self.cut_level;
            if sliced {
                // Cut in the middle of the sound: fade the last of it.
                let left = (high - self.pos) / (speed * f64::from(CUT_FADE * rate));
                level *= left.min(1.0) as f32;
            }
            frame[0] += l * gains.now.0 * level;
            frame[1] += r * gains.now.1 * level;
            self.pos += step;
        }
    }

    /// Sets where reading starts and how the envelope begins.
    fn prime(&mut self, p: &SamplerParams, last: f64) {
        self.primed = true;
        let Some(span) = slice_span(p, self.pitch, last) else {
            self.active = false;
            return;
        };
        self.span = span;
        let (low, high) = span;
        let offset = f64::from(p.start.clamp(0.0, 0.99)) * (high - low);
        self.pos = if p.reverse {
            // Just inside the end, so the frame read ahead is still there.
            (high - offset).min(high - 1e-6)
        } else {
            low + offset
        };
        if p.attack > 0.0 {
            self.env = 0.0;
            self.stage = Stage::Attack;
        } else {
            self.env = 1.0;
            self.stage = Stage::Decay;
        }
    }

    /// Counts the frames of the block down to a cut, then starts its fade.
    /// Counted before the note's own start delay, as the cut's time is.
    #[inline]
    fn count_down_cut(&mut self) {
        match self.cut_in {
            Some(0) => {
                self.cut_in = None;
                self.cutting = true;
            }
            Some(frames) => self.cut_in = Some(frames - 1),
            None => {}
        }
    }

    /// Moves the fade-in, decay, release and cut fade on one frame. False
    /// once the note has died away.
    #[inline]
    fn step_sampler_envelope(
        &mut self,
        one_shot: bool,
        attack: f32,
        decay: f32,
        release: f32,
        cut: f32,
    ) -> bool {
        // Let go before the fade-in finished: fade out from where it got to.
        if self.released && !one_shot && self.stage == Stage::Attack {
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
            Stage::Decay | Stage::Release => self.env *= decay,
        }
        if self.released && !one_shot {
            self.env *= release;
        }
        if self.cutting {
            self.cut_level -= cut;
        }
        let finished = self.cut_level <= 0.0 || (self.stage != Stage::Attack && self.env < SILENT);
        if finished {
            self.active = false;
        }
        !finished
    }
}

/// The part of the sample a key plays: all of it, or its slice of a break.
/// `None` for a key with no slice.
fn slice_span(p: &SamplerParams, key: u8, last: f64) -> Option<(f64, f64)> {
    if p.slices.is_empty() {
        return Some((0.0, last));
    }
    let index = usize::from(key.checked_sub(p.root)?);
    // On a whole frame, so a slice sounds just as it does in the break.
    let frame = |s: f32| (f64::from(s) * (last + 1.0)).round().min(last);
    let start = frame(*p.slices.get(index)?);
    let end = p.slices.get(index + 1).map_or(last, |&s| frame(s));
    Some((start, end))
}

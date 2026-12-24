//! Recordings on the playlist. Each block is read from where the song is, so
//! playing can start in the middle of one, and one can be moved, cut or
//! stretched while it plays.

use super::{Engine, BLOCK};
use crate::voice::pan_gains;
use fader_core::PPQ;

/// Fade at a cut edge, so it never clicks.
const EDGE_SECONDS: f64 = 0.002;

impl Engine {
    /// Plays the song's recordings for a block that began at song tick
    /// `at`, or fades out what was sounding when there is none.
    pub(super) fn render_clips(&mut self, frames: usize, at: Option<f64>) {
        let last = self.clips_next;
        self.clips_next = at.map(|_| self.pos);
        if at.is_some() && at == last {
            return self.add_clips(frames, at.unwrap_or(0.0), |_| 1.0);
        }
        // Started, stopped or moved: cross from the old place to the new.
        let along = |i: usize| i as f32 / frames as f32;
        if let Some(last) = last {
            self.add_clips(frames, last, |i| 1.0 - along(i));
        }
        if let Some(at) = at {
            let fresh = last.is_none() && self.at_a_start(at);
            self.add_clips(frames, at, |i| if fresh { 1.0 } else { along(i) });
        }
    }

    /// Whether every recording sounding at a tick only starts there, so its
    /// attack should not be faded in.
    fn at_a_start(&self, at: f64) -> bool {
        let project = &self.snap.project;
        project
            .audio
            .iter()
            .filter(|c| (f64::from(c.start)..f64::from(c.end())).contains(&at))
            .all(|c| at - f64::from(c.start) < 1.0)
    }

    fn add_clips(&mut self, frames: usize, at: f64, gain: impl Fn(usize) -> f32) {
        debug_assert!(frames <= BLOCK);
        let snap = &*self.snap;
        let project = &snap.project;
        if project.audio.is_empty() {
            return;
        }
        let per_frame = f64::from(project.bpm) * f64::from(PPQ) / (60.0 * f64::from(self.rate));
        let end = f64::from(project.song_ticks());
        let tracks = self.fx.len().min(project.mixer.len());
        for (index, clip) in project.audio.iter().enumerate() {
            let Some(sample) = snap.audio.get(index).and_then(|s| s.as_deref()) else {
                continue;
            };
            if clip.mute || sample.frames() < 2 {
                continue;
            }
            let (start, stop) = (f64::from(clip.start), f64::from(clip.end()));
            let until = at + frames as f64 * per_frame;
            // Past the end of the song, playing goes round to its start.
            let wraps = until > end && until - end > start;
            if !(until > start && at < stop) && !wraps {
                continue;
            }
            let track = if clip.mixer_track < tracks {
                clip.mixer_track
            } else {
                0
            };
            let bus = &mut self.bus[track][..frames * 2];
            let (left, right) = pan_gains(0.0);
            let edge = EDGE_SECONDS * f64::from(self.rate) * per_frame;
            // Frames of the sample, which may be a stretched copy, a tick.
            let step = clip.seconds_per_tick(project.bpm) * sample.stretch * f64::from(sample.rate);
            let first = f64::from(clip.offset) * sample.stretch * f64::from(sample.rate);
            let limit = (sample.frames() - 1) as f64;
            for (i, frame) in bus.chunks_exact_mut(2).enumerate() {
                let mut tick = at + i as f64 * per_frame;
                if tick >= end {
                    tick -= end;
                }
                if !(start..stop).contains(&tick) {
                    continue;
                }
                let pos = first + (tick - start) * step;
                if pos >= limit {
                    continue;
                }
                let mut level = clip.volume * gain(i);
                level *= ((stop - tick) / edge).min(1.0) as f32;
                if clip.offset > 0.0 {
                    level *= ((tick - start) / edge).min(1.0) as f32;
                }
                let whole = pos as usize;
                let t = (pos - whole as f64) as f32;
                let d = &sample.data;
                let read = |side: usize| {
                    let a = d[whole * 2 + side];
                    a + (d[whole * 2 + 2 + side] - a) * t
                };
                frame[0] += read(0) * level * left;
                frame[1] += read(1) * level * right;
            }
        }
    }
}

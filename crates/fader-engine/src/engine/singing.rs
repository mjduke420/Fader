//! The engine's side of singing along: mixing the finished voice into its
//! mixer track, and starting a recording on the music's next line.

use super::{Engine, Garbage};
use crate::singing::{Line, TakeProgress, VoiceTake};
use fader_core::{PPQ, TICKS_PER_BAR};

impl Engine {
    /// True while the keyboard plays the vocoder instead of a channel.
    pub(super) fn vocoding(&self) -> bool {
        self.singer.plugged_in() && !self.singer.has_guitar() && self.snap.project.voice.vocoder.on
    }

    /// A key went down for the vocoder: it sings the nearest note in the
    /// song's key while that is locked.
    pub(super) fn vocoder_key(&mut self, key: u8, vel: u8) {
        let note = self.snap.project.vocoder_note(key);
        self.singer.vocoder.press(note, key, vel);
    }

    pub(super) fn record_voice(&mut self, take: Box<VoiceTake>) {
        if !self.singer.plugged_in() {
            self.discard(Garbage::Take(take));
            return;
        }
        // From a standstill the first line is right now, which no one can
        // sing on: play up to the next one first.
        let lead_in = u32::from(!self.playing);
        self.playing = true;
        if let Some(old) = self.take.arm(take, lead_in) {
            self.discard(Garbage::Take(old));
        }
    }

    pub(super) fn cancel_take(&mut self) {
        if let Some(take) = self.take.cancel() {
            self.shared.voice.take.publish(TakeProgress::Idle);
            self.discard(Garbage::Take(take));
        }
    }

    /// Ticks between the lines a take may start on: the pattern's length, a
    /// bar of the song, or live mode's launch grid.
    fn take_grid(&self) -> u32 {
        if self.live {
            return self.launch_grid as u32;
        }
        if self.song_mode {
            return TICKS_PER_BAR;
        }
        let project = &self.snap.project;
        project.pattern_ticks(self.pattern.min(project.patterns.len().saturating_sub(1)))
    }

    /// Finds the line in the coming block, before the playhead moves past it.
    pub(super) fn find_take_line(&mut self, frames: usize) {
        if !self.take.active() {
            return;
        }
        let grid = self.take_grid().max(1);
        let (frame, away) = self.next_multiple(grid, frames);
        self.take_line = frame.map(|frame| {
            let tick = (self.pos + away).round() as u32;
            Line {
                frame: frame as usize,
                tick: if self.song_mode && !self.live {
                    // The end of the song is its beginning again.
                    tick % self.snap.project.song_ticks().max(1)
                } else {
                    tick
                },
            }
        });
        let beats = |ticks: f64| (ticks / f64::from(PPQ)) as f32;
        let progress = self.take.progress(beats(away), beats(f64::from(grid)));
        self.shared.voice.take.publish(progress);
    }

    /// Runs the microphone through its effects, or the guitar as it is, into
    /// the mixer and the take.
    pub(super) fn render_singer(&mut self, frames: usize) {
        let project = &self.snap.project;
        let guitar = self.singer.has_guitar();
        let shown = &self.shared.voice;
        let [voice, right] = &mut self.voice_out;
        let (voice, right) = (&mut voice[..frames], &mut right[..frames]);
        let plugged_in = if guitar {
            self.singer
                .play_guitar(project.guitar.gate, shown, voice, right)
        } else {
            self.singer.sing(&project.voice, self.bend, shown, voice)
        };
        if !plugged_in {
            return;
        }
        let (level, mixer_track, delay, right) = if guitar {
            let settings = &project.guitar;
            let delay = self.singer.guitar_delay();
            (settings.level, settings.mixer_track, delay, &*right)
        } else {
            let settings = &project.voice;
            let delay = self.singer.delay(settings);
            (settings.level, settings.mixer_track, delay, &*voice)
        };
        if self.monitor {
            let track = if mixer_track < self.fx.len().min(project.mixer.len()) {
                mixer_track
            } else {
                0
            };
            let bus = &mut self.bus[track][..frames * 2];
            for (frame, (l, r)) in bus.chunks_exact_mut(2).zip(voice.iter().zip(right)) {
                frame[0] += l * level;
                frame[1] += r * level;
            }
        }
        let done = self
            .take
            .record(voice, right, self.take_line, delay, project.bpm, self.rate);
        if let Some(take) = done {
            self.shared.voice.take.publish(TakeProgress::Idle);
            self.discard(Garbage::Take(take));
        }
    }
}

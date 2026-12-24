//! Recordings placed straight on the playlist, and following the tempo: how
//! much longer or shorter a recording has to be made to stay in time.

use crate::{
    Channel, Instrument, Note, Pattern, Project, MAX_CHANNELS, MAX_NAME_LEN, MAX_PATTERNS,
    PLAYLIST_TRACKS, PPQ, ROOT_NOTE, SAMPLER_MAX_TUNE, TICKS_PER_BAR,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MAX_AUDIO_CLIPS: usize = 1_000;
/// The shortest an audio clip can be cut: a 32nd note.
pub const MIN_AUDIO_TICKS: u32 = PPQ / 8;
const MAX_AUDIO_TICKS: u32 = 1_000 * TICKS_PER_BAR;
/// How far a recording can be stretched or squeezed.
pub const STRETCH_RANGE: (f64, f64) = (0.25, 4.0);
/// The most slices a break is cut into: a key each, from the root up.
pub const MAX_SLICES: usize = 64;
/// Tempos a recording can say it was made at.
pub const FOLLOW_BPM_RANGE: (f32, f32) = (20.0, 400.0);

/// How many times its length a recording made at `recorded` bpm must be
/// played at to keep time at `bpm`, before `tune` semitones speed it up.
/// `recorded` of 0 is one that does not follow the tempo: it keeps its length.
pub fn stretch_for(recorded: f32, tune: f32, bpm: f32) -> f64 {
    let pace = if recorded > 0.0 {
        f64::from(recorded) / f64::from(bpm)
    } else {
        1.0
    };
    (pace * 2f64.powf(f64::from(tune) / 12.0)).clamp(STRETCH_RANGE.0, STRETCH_RANGE.1)
}

/// A recording on a playlist track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    pub path: PathBuf,
    pub name: String,
    pub track: usize,
    /// Start and length, in ticks of the song.
    pub start: u32,
    pub len: u32,
    /// Seconds into the recording that it starts from.
    #[serde(default)]
    pub offset: f32,
    /// The tempo it was recorded at, to follow the song's; 0 plays it at its
    /// own speed whatever the tempo.
    #[serde(default)]
    pub follow_bpm: f32,
    /// Semitones up or down, without changing its length.
    #[serde(default)]
    pub tune: f32,
    pub volume: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub mixer_track: usize,
}

impl AudioClip {
    pub fn end(&self) -> u32 {
        self.start + self.len
    }

    /// Seconds of the recording that go by in a tick of the song.
    pub fn seconds_per_tick(&self, bpm: f32) -> f64 {
        let bpm = if self.follow_bpm > 0.0 {
            self.follow_bpm
        } else {
            bpm
        };
        60.0 / (f64::from(bpm) * f64::from(PPQ))
    }

    /// Moves its start to `tick` of the song, keeping its sound in place.
    pub fn trim_start(&mut self, tick: u32, bpm: f32) {
        // Back no further than the top of the recording.
        let per_tick = self.seconds_per_tick(bpm);
        let spare = (f64::from(self.offset) / per_tick + 1e-3).floor() as u32;
        let earliest = self.start.saturating_sub(spare);
        let end = self.end();
        let tick = tick.clamp(earliest, end.saturating_sub(MIN_AUDIO_TICKS).max(earliest));
        let moved = f64::from(tick) - f64::from(self.start);
        self.offset = (f64::from(self.offset) + moved * per_tick).max(0.0) as f32;
        self.start = tick;
        self.len = end - tick;
    }

    /// Moves its end to `tick` of the song, no further than the recording
    /// (`total` seconds long) lasts.
    pub fn trim_end(&mut self, tick: u32, bpm: f32, total: f64) {
        let left = (total - f64::from(self.offset)) / self.seconds_per_tick(bpm);
        let most = (left.ceil().max(0.0) as u32).max(MIN_AUDIO_TICKS);
        self.len = tick.saturating_sub(self.start).clamp(MIN_AUDIO_TICKS, most);
    }

    /// Makes what it plays now last `bars` bars, and follow the tempo.
    pub fn fit_bars(&mut self, bars: u32, bpm: f32) {
        let seconds = self.seconds_per_tick(bpm) * f64::from(self.len);
        self.follow_bpm = (f64::from(bars) * 240.0 / seconds) as f32;
        self.follow_bpm = self
            .follow_bpm
            .clamp(FOLLOW_BPM_RANGE.0, FOLLOW_BPM_RANGE.1);
        self.len = bars.max(1) * TICKS_PER_BAR;
    }
}

/// How many bars a loop of `seconds` most likely is, at about this tempo.
pub fn loop_bars(seconds: f64, bpm: f32) -> u32 {
    let off = |bars: u32| {
        (f64::from(bars) * 240.0 / seconds / f64::from(bpm))
            .log2()
            .abs()
    };
    [1, 2, 4, 8]
        .into_iter()
        .min_by(|&a, &b| off(a).total_cmp(&off(b)))
        .unwrap_or(1)
}

impl Project {
    /// Puts a recording of `seconds` on the playlist. `None` if it is full.
    pub fn add_audio_clip(
        &mut self,
        name: &str,
        path: PathBuf,
        seconds: f64,
        track: usize,
        start: u32,
    ) -> Option<usize> {
        if self.audio.len() >= MAX_AUDIO_CLIPS {
            return None;
        }
        let mut clip = AudioClip {
            path,
            name: name.chars().take(MAX_NAME_LEN).collect(),
            track: track.min(PLAYLIST_TRACKS - 1),
            start,
            len: MIN_AUDIO_TICKS,
            offset: 0.0,
            follow_bpm: 0.0,
            tune: 0.0,
            volume: 0.8,
            mute: false,
            mixer_track: 0,
        };
        clip.trim_end(u32::MAX, self.bpm, seconds);
        clip.len = clip.len.min(MAX_AUDIO_TICKS);
        self.audio.push(clip);
        Some(self.audio.len() - 1)
    }

    /// Cuts an audio clip in two at a tick of the song. False if it is not
    /// inside the clip.
    pub fn split_audio_clip(&mut self, index: usize, tick: u32) -> bool {
        let bpm = self.bpm;
        let full = self.audio.len() >= MAX_AUDIO_CLIPS;
        let Some(clip) = self.audio.get_mut(index) else {
            return false;
        };
        let room = clip.start + MIN_AUDIO_TICKS..=clip.end().saturating_sub(MIN_AUDIO_TICKS);
        if full || !room.contains(&tick) {
            return false;
        }
        let mut second = clip.clone();
        second.trim_start(tick, bpm);
        clip.len = tick - clip.start;
        self.audio.insert(index + 1, second);
        true
    }

    /// Makes a drum break playable: a channel with one slice on each key
    /// from C5 up, and a pattern that plays them in order. `starts` are where
    /// the slices begin, from 0 to 1 of its length. Returns the pattern and
    /// channel; `None` when there is nothing to cut or no room.
    pub fn add_break(
        &mut self,
        name: &str,
        path: PathBuf,
        seconds: f64,
        starts: &[f32],
    ) -> Option<(usize, usize)> {
        let slices = tidy_slices(starts);
        if slices.is_empty()
            || self.channels.len() >= MAX_CHANNELS
            || self.patterns.len() >= MAX_PATTERNS
        {
            return None;
        }
        let mut pattern = Pattern::new(name);
        pattern.bars = loop_bars(seconds, self.bpm);
        let ticks = pattern.ticks();
        let at = |fraction: f32| (fraction * ticks as f32).round() as u32;
        let ends = slices.iter().skip(1).map(|&s| at(s)).chain([ticks]);
        let notes: Vec<Note> = slices
            .iter()
            .zip(ends)
            .enumerate()
            .map(|(index, (&start, end))| Note {
                start: at(start).min(ticks - 1),
                len: end.saturating_sub(at(start)).max(1),
                pitch: ROOT_NOTE + index as u8,
                vel: 127,
                pan: 0.0,
                slide: false,
            })
            .collect();
        let mut channel = Channel::sampler(name, Some(path));
        if let Instrument::Sampler(params) = &mut channel.instrument {
            params.slices = slices;
            // Each slice stops the one before, as the break itself does.
            params.mono = true;
        }
        let channel = self.add_channel(channel);
        *pattern.notes_mut(channel) = notes;
        self.patterns.push(pattern);
        Some((self.patterns.len() - 1, channel))
    }

    pub(crate) fn sanitize_audio(&mut self) {
        self.audio.truncate(MAX_AUDIO_CLIPS);
        let tracks = self.mixer.len();
        for clip in &mut self.audio {
            if clip.name.chars().count() > MAX_NAME_LEN {
                clip.name = clip.name.chars().take(MAX_NAME_LEN).collect();
            }
            clip.track = clip.track.min(PLAYLIST_TRACKS - 1);
            clip.start = clip.start.min(10_000 * TICKS_PER_BAR);
            clip.len = clip.len.clamp(MIN_AUDIO_TICKS, MAX_AUDIO_TICKS);
            clip.offset = finite_or(clip.offset, 0.0).clamp(0.0, 36_000.0);
            clip.follow_bpm = tidy_follow(clip.follow_bpm);
            clip.tune = finite_or(clip.tune, 0.0).clamp(-SAMPLER_MAX_TUNE, SAMPLER_MAX_TUNE);
            clip.volume = finite_or(clip.volume, 0.8).clamp(0.0, 1.25);
            clip.mixer_track = clip.mixer_track.min(tracks - 1);
        }
    }
}

/// A recording's tempo made safe: in range, or 0 for none.
pub(crate) fn tidy_follow(bpm: f32) -> f32 {
    if bpm.is_finite() && bpm > 0.0 {
        bpm.clamp(FOLLOW_BPM_RANGE.0, FOLLOW_BPM_RANGE.1)
    } else {
        0.0
    }
}

/// Slice starts in order, within the sample, and not too many.
pub(crate) fn tidy_slices(starts: &[f32]) -> Vec<f32> {
    let mut slices: Vec<f32> = starts
        .iter()
        .copied()
        .filter(|s| (0.0..1.0).contains(s))
        .collect();
    slices.sort_by(f32::total_cmp);
    slices.dedup();
    slices.truncate(MAX_SLICES);
    slices
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At 120 bpm a bar is two seconds.
    fn project() -> Project {
        let mut p = Project::new();
        p.bpm = 120.0;
        p
    }

    fn with_clip(seconds: f64) -> Project {
        let mut p = project();
        p.add_audio_clip("Take", "/t.wav".into(), seconds, 3, TICKS_PER_BAR);
        p
    }

    #[test]
    fn a_recording_lasts_as_long_as_it_is() {
        let p = with_clip(4.0);
        let clip = &p.audio[0];
        assert_eq!((clip.start, clip.len), (TICKS_PER_BAR, 2 * TICKS_PER_BAR));
        assert_eq!(p.song_ticks(), 3 * TICKS_PER_BAR);
        assert!(!p.track_free(3, 2, 1));
        assert!(p.track_free(3, 3, 1));
        // The song still ends on a bar.
        assert_eq!(with_clip(4.1).song_ticks(), 4 * TICKS_PER_BAR);
    }

    #[test]
    fn a_new_curve_does_not_land_on_a_recording() {
        let mut p = with_clip(4.0);
        p.audio[0].track = 0;
        let target = crate::AutoTarget::MixerVolume(0);
        let curve = p.automate(target).unwrap();
        assert_ne!(p.automation[curve].track, 0);
    }

    #[test]
    fn trimming_keeps_the_sound_where_it_was() {
        let mut p = with_clip(4.0);
        let clip = &mut p.audio[0];
        clip.trim_start(TICKS_PER_BAR + PPQ, 120.0);
        assert_eq!(clip.offset, 0.5);
        assert_eq!(clip.end(), 3 * TICKS_PER_BAR);
        clip.trim_start(0, 120.0);
        assert_eq!((clip.start, clip.offset), (TICKS_PER_BAR, 0.0), "all of it");
        clip.trim_end(TICKS_PER_BAR + PPQ, 120.0, 4.0);
        assert_eq!(clip.len, PPQ);
        clip.trim_end(u32::MAX, 120.0, 4.0);
        assert_eq!(clip.len, 2 * TICKS_PER_BAR, "no longer than it is");
        clip.trim_end(0, 120.0, 4.0);
        assert_eq!(clip.len, MIN_AUDIO_TICKS);
    }

    #[test]
    fn a_split_plays_on_across_the_cut() {
        let mut p = with_clip(4.0);
        assert!(!p.split_audio_clip(0, TICKS_PER_BAR), "nothing before it");
        assert!(p.split_audio_clip(0, 2 * TICKS_PER_BAR));
        assert_eq!(p.audio.len(), 2);
        assert_eq!(p.audio[0].end(), p.audio[1].start);
        assert_eq!((p.audio[1].offset, p.audio[1].len), (2.0, TICKS_PER_BAR));
    }

    #[test]
    fn fitting_to_bars_finds_the_tempo_it_was_made_at() {
        let mut p = with_clip(3.0);
        p.audio[0].fit_bars(2, 120.0);
        let clip = &p.audio[0];
        assert_eq!(clip.len, 2 * TICKS_PER_BAR);
        assert!((clip.follow_bpm - 160.0).abs() < 0.5, "{}", clip.follow_bpm);
        // Two bars of it are still its three seconds.
        let seconds = clip.seconds_per_tick(120.0) * f64::from(clip.len);
        assert!((seconds - 3.0).abs() < 0.01);
    }

    #[test]
    fn stretching_makes_up_for_the_tempo_and_the_tuning() {
        assert_eq!(stretch_for(0.0, 0.0, 90.0), 1.0);
        assert_eq!(stretch_for(120.0, 0.0, 60.0), 2.0);
        assert_eq!(stretch_for(120.0, 12.0, 120.0), 2.0, "an octave up");
        assert_eq!(stretch_for(400.0, 0.0, 40.0), STRETCH_RANGE.1);
    }

    #[test]
    fn a_break_becomes_a_slice_a_key_and_plays_in_order() {
        let mut p = project();
        p.bpm = 170.0;
        // Two bars at 172 bpm.
        let seconds = 2.0 * 240.0 / 172.0;
        let starts = [0.0, 0.25, 0.375, 0.75];
        let (pattern, channel) = p
            .add_break("Amen", "/a.wav".into(), seconds, &starts)
            .unwrap();
        assert_eq!(p.patterns[pattern].bars, 2);
        let notes = p.patterns[pattern].notes(channel);
        let played: Vec<_> = notes.iter().map(|n| (n.start, n.len, n.pitch)).collect();
        assert_eq!(
            played,
            [(0, 192, 60), (192, 96, 61), (288, 288, 62), (576, 192, 63)]
        );
        let before = p.clone();
        p.sanitize();
        assert!(p == before);
        assert_eq!(p.add_break("None", "/a.wav".into(), 1.0, &[]), None);
    }

    #[test]
    fn a_loop_is_the_number_of_bars_nearest_the_tempo() {
        assert_eq!(loop_bars(2.0, 120.0), 1);
        assert_eq!(loop_bars(240.0 / 174.0 * 4.0, 170.0), 4);
        assert_eq!(loop_bars(60.0, 120.0), 8);
    }

    #[test]
    fn sanitize_tames_wild_clips() {
        let mut p = with_clip(4.0);
        let clip = &mut p.audio[0];
        clip.len = 0;
        clip.offset = f32::NAN;
        clip.follow_bpm = -3.0;
        clip.mixer_track = 900;
        clip.track = 900;
        p.sanitize();
        let clip = &p.audio[0];
        assert_eq!(clip.len, MIN_AUDIO_TICKS);
        assert_eq!((clip.offset, clip.follow_bpm), (0.0, 0.0));
        assert!(clip.mixer_track < p.mixer.len() && clip.track < PLAYLIST_TRACKS);
    }
}

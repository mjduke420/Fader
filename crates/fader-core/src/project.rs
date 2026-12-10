//! Editing operations on a [`Project`], plus loading and saving.

use crate::model::*;

fn mix_track_name(index: usize) -> String {
    if index == 0 {
        "Master".to_string()
    } else {
        format!("Insert {index}")
    }
}

impl Default for Project {
    fn default() -> Self {
        Self::new()
    }
}

impl Project {
    /// An empty project with one empty pattern.
    pub fn new() -> Self {
        Self {
            bpm: 130.0,
            channels: Vec::new(),
            patterns: vec![Pattern::new("Pattern 1")],
            clips: Vec::new(),
            mixer: (0..MIXER_TRACKS)
                .map(|i| MixTrack::new(mix_track_name(i)))
                .collect(),
        }
    }

    /// Adds a mixer insert, up to the limit. Returns its index.
    pub fn add_mixer_track(&mut self) -> Option<usize> {
        if self.mixer.len() >= MAX_MIXER_TRACKS {
            return None;
        }
        self.mixer
            .push(MixTrack::new(mix_track_name(self.mixer.len())));
        Some(self.mixer.len() - 1)
    }

    /// Sends a mixer track's output to another track. Refused if it would
    /// make a loop, or for the master, which only plays to the speakers.
    pub fn route_track(&mut self, track: usize, output: usize) -> bool {
        let allowed = self.can_route(track, output);
        if allowed {
            self.mixer[track].output = output;
        }
        allowed
    }

    /// Whether `track` may play into `output` without making a loop.
    pub fn can_route(&self, track: usize, output: usize) -> bool {
        if track == 0 || track >= self.mixer.len() || output >= self.mixer.len() {
            return false;
        }
        let mut hop = output;
        for _ in 0..self.mixer.len() {
            if hop == track {
                return false;
            }
            if hop == 0 {
                return true;
            }
            hop = self.mixer[hop].output;
        }
        false
    }

    /// The inserts in the order they must be mixed: every track before the
    /// track it plays into. The master, always last, is not included.
    pub fn mixer_order(&self) -> Vec<usize> {
        let depth = |track: usize| {
            let mut hop = track;
            let mut depth = 0;
            while hop != 0 && depth <= self.mixer.len() {
                hop = self.mixer.get(hop).map_or(0, |t| t.output);
                depth += 1;
            }
            depth
        };
        let mut order: Vec<usize> = (1..self.mixer.len()).collect();
        order.sort_by_key(|&track| std::cmp::Reverse(depth(track)));
        order
    }

    pub fn add_channel(&mut self, channel: Channel) -> usize {
        self.channels.push(channel);
        self.channels.len() - 1
    }

    /// Removes a channel and its notes from every pattern.
    pub fn remove_channel(&mut self, index: usize) {
        if index >= self.channels.len() {
            return;
        }
        self.channels.remove(index);
        for pattern in &mut self.patterns {
            if index < pattern.notes.len() {
                pattern.notes.remove(index);
            }
        }
    }

    /// Duplicates a channel, with its notes, right after the original.
    pub fn clone_channel(&mut self, index: usize) -> Option<usize> {
        let mut copy = self.channels.get(index)?.clone();
        copy.name = format!("{} #2", copy.name);
        self.channels.insert(index + 1, copy);
        for pattern in &mut self.patterns {
            let notes = pattern.notes(index).to_vec();
            pattern.notes_mut(index);
            pattern.notes.insert(index + 1, notes);
        }
        Some(index + 1)
    }

    pub fn add_pattern(&mut self) -> usize {
        let name = format!("Pattern {}", self.patterns.len() + 1);
        self.patterns.push(Pattern::new(name));
        self.patterns.len() - 1
    }

    /// Removes a pattern and its clips. The last pattern is never removed.
    pub fn remove_pattern(&mut self, index: usize) {
        if self.patterns.len() <= 1 || index >= self.patterns.len() {
            return;
        }
        self.patterns.remove(index);
        self.clips.retain(|c| c.pattern != index);
        for clip in &mut self.clips {
            if clip.pattern > index {
                clip.pattern -= 1;
            }
        }
    }

    pub fn pattern_ticks(&self, pattern: usize) -> u32 {
        self.patterns
            .get(pattern)
            .map_or(TICKS_PER_BAR, Pattern::ticks)
    }

    /// Length of the arrangement: the end of the last clip, or four bars when
    /// the playlist is empty.
    pub fn song_ticks(&self) -> u32 {
        self.clips
            .iter()
            .map(|c| c.bar * TICKS_PER_BAR + self.pattern_ticks(c.pattern))
            .max()
            .unwrap_or(4 * TICKS_PER_BAR)
    }

    pub fn step_on(&self, pattern: usize, channel: usize, step: u32) -> bool {
        let range = step_range(step);
        self.patterns
            .get(pattern)
            .is_some_and(|p| p.notes(channel).iter().any(|n| range.contains(&n.start)))
    }

    /// Channel-rack step button: clears the step if anything starts in it,
    /// otherwise adds a one-step note at the root pitch.
    pub fn toggle_step(&mut self, pattern: usize, channel: usize, step: u32) {
        if channel >= self.channels.len() {
            return;
        }
        let Some(pattern) = self.patterns.get_mut(pattern) else {
            return;
        };
        let range = step_range(step);
        let notes = pattern.notes_mut(channel);
        if notes.iter().any(|n| range.contains(&n.start)) {
            notes.retain(|n| !range.contains(&n.start));
        } else {
            notes.push(Note {
                start: range.start,
                len: TICKS_PER_STEP,
                pitch: ROOT_NOTE,
                vel: 100,
            });
        }
    }

    /// Forces a project into a shape the engine and UI can rely on. Loaded
    /// files are external data, so nothing in them is trusted.
    pub fn sanitize(&mut self) {
        self.bpm = finite_or(self.bpm, 130.0).clamp(MIN_BPM, MAX_BPM);
        self.mixer.truncate(MAX_MIXER_TRACKS);
        while self.mixer.len() < MIXER_TRACKS {
            self.mixer
                .push(MixTrack::new(mix_track_name(self.mixer.len())));
        }
        self.sanitize_routing();
        for track in &mut self.mixer {
            track.volume = finite_or(track.volume, 0.8).clamp(0.0, 1.25);
            track.pan = finite_or(track.pan, 0.0).clamp(-1.0, 1.0);
            sanitize_fx(&mut track.fx);
        }
        if self.patterns.is_empty() {
            self.patterns.push(Pattern::new("Pattern 1"));
        }
        self.channels.truncate(MAX_CHANNELS);
        self.patterns.truncate(MAX_PATTERNS);
        self.clips.truncate(MAX_CLIPS);
        let channel_count = self.channels.len();
        let max_ticks = MAX_PATTERN_BARS * TICKS_PER_BAR;
        for pattern in &mut self.patterns {
            pattern.bars = pattern.bars.clamp(1, MAX_PATTERN_BARS);
            pattern.notes.truncate(channel_count);
            for notes in &mut pattern.notes {
                notes.truncate(MAX_NOTES_PER_CHANNEL);
                for note in notes.iter_mut() {
                    note.pitch = note.pitch.min(127);
                    note.vel = note.vel.clamp(1, 127);
                    note.start = note.start.min(max_ticks - 1);
                    note.len = note.len.clamp(1, max_ticks);
                }
            }
        }
        for channel in &mut self.channels {
            channel.volume = finite_or(channel.volume, 0.8).clamp(0.0, 1.25);
            channel.pan = finite_or(channel.pan, 0.0).clamp(-1.0, 1.0);
            channel.mixer_track = channel.mixer_track.min(self.mixer.len() - 1);
            if let Instrument::Synth(s) = &mut channel.instrument {
                sanitize_synth(s);
            }
        }
        let pattern_count = self.patterns.len();
        self.clips
            .retain(|c| c.pattern < pattern_count && c.track < PLAYLIST_TRACKS && c.bar < 10_000);
    }

    /// Sends any track whose output is missing, itself or part of a loop
    /// back to the master.
    fn sanitize_routing(&mut self) {
        let count = self.mixer.len();
        self.mixer[0].output = 0;
        for track in 1..count {
            let mut hop = self.mixer[track].output;
            let mut hops = 0;
            while hop != 0 && hop < count && hop != track && hops < count {
                hop = self.mixer[hop].output;
                hops += 1;
            }
            if hop != 0 {
                self.mixer[track].output = 0;
            }
        }
    }

    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("could not encode the project: {e}"))
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let mut project: Project =
            serde_json::from_str(text).map_err(|e| format!("not a valid Fader project: {e}"))?;
        project.sanitize();
        Ok(project)
    }
}

fn step_range(step: u32) -> std::ops::Range<u32> {
    let start = step * TICKS_PER_STEP;
    start..start + TICKS_PER_STEP
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

fn sanitize_fx(fx: &mut TrackFx) {
    fx.filter.cutoff = finite_or(fx.filter.cutoff, 2000.0).clamp(20.0, 20_000.0);
    fx.filter.resonance = finite_or(fx.filter.resonance, 0.2).clamp(0.0, 1.0);
    fx.delay.steps = fx.delay.steps.clamp(1, 16);
    fx.delay.feedback = finite_or(fx.delay.feedback, 0.35).clamp(0.0, 0.9);
    fx.delay.mix = finite_or(fx.delay.mix, 0.3).clamp(0.0, 1.0);
    fx.reverb.size = finite_or(fx.reverb.size, 0.6).clamp(0.0, 1.0);
    fx.reverb.damp = finite_or(fx.reverb.damp, 0.5).clamp(0.0, 1.0);
    fx.reverb.mix = finite_or(fx.reverb.mix, 0.25).clamp(0.0, 1.0);
}

fn sanitize_synth(s: &mut SynthParams) {
    for osc in &mut s.osc {
        osc.coarse = osc.coarse.clamp(-48, 48);
        osc.fine = finite_or(osc.fine, 0.0).clamp(-100.0, 100.0);
        osc.level = finite_or(osc.level, 0.5).clamp(0.0, 1.0);
    }
    s.attack = finite_or(s.attack, 0.005).clamp(0.0, 10.0);
    s.decay = finite_or(s.decay, 0.25).clamp(0.0, 10.0);
    s.sustain = finite_or(s.sustain, 0.6).clamp(0.0, 1.0);
    s.release = finite_or(s.release, 0.2).clamp(0.0, 10.0);
    s.cutoff = finite_or(s.cutoff, 4000.0).clamp(20.0, 20_000.0);
    s.resonance = finite_or(s.resonance, 0.2).clamp(0.0, 1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_channel_project() -> Project {
        let mut p = Project::new();
        p.add_channel(Channel::sampler("Kick", None));
        p.add_channel(Channel::synth("Lead"));
        p
    }

    #[test]
    fn toggle_step_adds_then_removes() {
        let mut p = two_channel_project();
        p.toggle_step(0, 0, 4);
        assert!(p.step_on(0, 0, 4));
        assert!(!p.step_on(0, 0, 3));
        assert_eq!(p.patterns[0].notes(0)[0].start, 4 * TICKS_PER_STEP);
        p.toggle_step(0, 0, 4);
        assert!(!p.step_on(0, 0, 4));
    }

    #[test]
    fn toggle_step_ignores_missing_channel_or_pattern() {
        let mut p = two_channel_project();
        p.toggle_step(0, 9, 0);
        p.toggle_step(7, 0, 0);
        assert!(p.patterns[0].is_empty());
    }

    #[test]
    fn remove_channel_drops_its_notes_and_shifts_the_rest() {
        let mut p = two_channel_project();
        p.toggle_step(0, 0, 0);
        p.toggle_step(0, 1, 8);
        p.remove_channel(0);
        assert_eq!(p.channels.len(), 1);
        assert!(p.step_on(0, 0, 8));
        assert!(!p.step_on(0, 0, 0));
    }

    #[test]
    fn clone_channel_copies_notes() {
        let mut p = two_channel_project();
        p.toggle_step(0, 0, 2);
        p.toggle_step(0, 1, 5);
        assert_eq!(p.clone_channel(0), Some(1));
        assert_eq!(p.channels.len(), 3);
        assert!(p.step_on(0, 1, 2));
        assert!(p.step_on(0, 2, 5));
    }

    #[test]
    fn remove_pattern_fixes_clip_indices() {
        let mut p = two_channel_project();
        p.add_pattern();
        p.add_pattern();
        p.clips = vec![
            Clip {
                pattern: 0,
                track: 0,
                bar: 0,
            },
            Clip {
                pattern: 1,
                track: 0,
                bar: 1,
            },
            Clip {
                pattern: 2,
                track: 0,
                bar: 2,
            },
        ];
        p.remove_pattern(1);
        assert_eq!(p.patterns.len(), 2);
        assert_eq!(
            p.clips.iter().map(|c| c.pattern).collect::<Vec<_>>(),
            vec![0, 1]
        );
    }

    #[test]
    fn last_pattern_cannot_be_removed() {
        let mut p = Project::new();
        p.remove_pattern(0);
        assert_eq!(p.patterns.len(), 1);
    }

    #[test]
    fn song_length_is_end_of_last_clip() {
        let mut p = two_channel_project();
        assert_eq!(p.song_ticks(), 4 * TICKS_PER_BAR);
        p.patterns[0].bars = 2;
        p.clips.push(Clip {
            pattern: 0,
            track: 0,
            bar: 3,
        });
        assert_eq!(p.song_ticks(), 5 * TICKS_PER_BAR);
    }

    #[test]
    fn json_round_trip() {
        let mut p = two_channel_project();
        p.toggle_step(0, 0, 0);
        p.clips.push(Clip {
            pattern: 0,
            track: 2,
            bar: 4,
        });
        let back = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn from_json_rejects_garbage() {
        assert!(Project::from_json("{\"bpm\": true}").is_err());
        assert!(Project::from_json("not json").is_err());
    }

    #[test]
    fn sanitize_repairs_bad_values() {
        let mut p = two_channel_project();
        p.bpm = f32::NAN;
        p.mixer.clear();
        p.channels[0].mixer_track = 99;
        p.channels[0].volume = f32::INFINITY;
        p.patterns.clear();
        p.clips.push(Clip {
            pattern: 5,
            track: 0,
            bar: 0,
        });
        p.sanitize();
        assert_eq!(p.bpm, 130.0);
        assert_eq!(p.mixer.len(), MIXER_TRACKS);
        assert_eq!(p.channels[0].mixer_track, MIXER_TRACKS - 1);
        assert_eq!(p.channels[0].volume, 0.8);
        assert_eq!(p.patterns.len(), 1);
        assert!(p.clips.is_empty());
    }

    #[test]
    fn sanitize_clamps_note_positions_and_counts() {
        let mut p = two_channel_project();
        let wild = Note {
            start: u32::MAX,
            len: u32::MAX,
            pitch: 200,
            vel: 0,
        };
        *p.patterns[0].notes_mut(0) = vec![wild; MAX_NOTES_PER_CHANNEL + 5];
        p.sanitize();
        let notes = p.patterns[0].notes(0);
        let max_ticks = MAX_PATTERN_BARS * TICKS_PER_BAR;
        assert_eq!(notes.len(), MAX_NOTES_PER_CHANNEL);
        assert_eq!(notes[0].start, max_ticks - 1);
        assert_eq!(notes[0].len, max_ticks);
        assert_eq!(notes[0].pitch, 127);
        assert_eq!(notes[0].vel, 1);
        // The sum the piano roll and engine compute can no longer overflow.
        assert!(notes[0].start.checked_add(notes[0].len).is_some());
    }

    #[test]
    fn mixer_grows_one_insert_at_a_time_up_to_the_limit() {
        let mut p = Project::new();
        assert_eq!(p.add_mixer_track(), Some(MIXER_TRACKS));
        assert_eq!(p.mixer[MIXER_TRACKS].name, format!("Insert {MIXER_TRACKS}"));
        while p.add_mixer_track().is_some() {}
        assert_eq!(p.mixer.len(), MAX_MIXER_TRACKS);
        p.sanitize();
        assert_eq!(p.mixer.len(), MAX_MIXER_TRACKS);
    }

    #[test]
    fn routing_refuses_loops_and_the_master() {
        let mut p = Project::new();
        assert!(p.route_track(1, 2));
        assert!(p.route_track(2, 3));
        assert!(!p.route_track(3, 1), "3 -> 1 -> 2 -> 3 is a loop");
        assert!(!p.route_track(2, 2));
        assert!(!p.route_track(0, 1));
        assert!(!p.route_track(1, 99));
        assert_eq!(p.mixer[3].output, 0);
    }

    #[test]
    fn mixer_order_puts_a_track_before_the_one_it_plays_into() {
        let mut p = Project::new();
        p.route_track(5, 2);
        p.route_track(2, 7);
        let order = p.mixer_order();
        let place = |track: usize| order.iter().position(|&t| t == track).unwrap();
        assert_eq!(order.len(), MIXER_TRACKS - 1);
        assert!(place(5) < place(2));
        assert!(place(2) < place(7));
    }

    #[test]
    fn sanitize_breaks_routing_loops_from_a_loaded_file() {
        let mut p = Project::new();
        p.mixer[1].output = 2;
        p.mixer[2].output = 1;
        p.mixer[3].output = 3;
        p.mixer[4].output = 500;
        p.mixer[0].output = 4;
        p.sanitize();
        let order = p.mixer_order();
        assert_eq!(order.len(), MIXER_TRACKS - 1);
        for track in 0..p.mixer.len() {
            assert!(track == 0 || p.can_route(track, p.mixer[track].output));
        }
        assert_eq!(p.mixer[0].output, 0);
        assert_eq!(p.mixer[3].output, 0);
        assert_eq!(p.mixer[4].output, 0);
    }
}

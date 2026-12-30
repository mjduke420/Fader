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

/// What colour a mixer track is, from the rack channels reaching it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackColour {
    /// No channel plays into it.
    Unused,
    /// Every channel reaching it has this palette colour.
    One(usize),
    /// Channels of more than one colour reach it.
    Mixed,
}

impl TrackColour {
    fn with(self, place: usize) -> TrackColour {
        match self {
            TrackColour::Unused => TrackColour::One(place),
            TrackColour::One(own) if own == place => self,
            _ => TrackColour::Mixed,
        }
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
            audio: Vec::new(),
            key: crate::harmony::SongKey::default(),
            key_lock: true,
            mixer: (0..MIXER_TRACKS)
                .map(|i| {
                    let mut track = MixTrack::new(mix_track_name(i));
                    if i == 0 {
                        // Keeps a loud mix clean instead of clipping it.
                        track.fx.limiter = crate::dynamics::LimiterFx::master();
                    }
                    track
                })
                .collect(),
            automation: Vec::new(),
            track_names: Vec::new(),
            live: crate::live_set::LiveSet::default(),
            voice: crate::singing::VoiceSettings::default(),
            guitar: crate::guitar::GuitarSettings::default(),
        }
    }

    pub fn track_name(&self, track: usize) -> String {
        self.track_names
            .get(track)
            .filter(|name| !name.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| format!("Track {}", track + 1))
    }

    pub fn set_track_name(&mut self, track: usize, name: &str) {
        if track >= PLAYLIST_TRACKS {
            return;
        }
        if self.track_names.len() <= track {
            self.track_names.resize(track + 1, String::new());
        }
        self.track_names[track] = name.chars().take(MAX_NAME_LEN).collect();
    }

    /// Whether nothing sits on a playlist track over a run of bars.
    pub fn track_free(&self, track: usize, bar: u32, bars: u32) -> bool {
        let overlaps = |start: u32, len: u32| start < bar + bars && bar < start + len;
        let patterns = self.clips.iter().any(|c| {
            c.track == track && overlaps(c.bar, self.pattern_ticks(c.pattern) / TICKS_PER_BAR)
        });
        let curves = self
            .automation
            .iter()
            .any(|c| c.track == track && overlaps(c.bar, c.bars));
        let audio = self.audio.iter().any(|c| {
            let from = c.start / TICKS_PER_BAR;
            c.track == track && overlaps(from, c.end().div_ceil(TICKS_PER_BAR) - from)
        });
        !patterns && !curves && !audio
    }

    /// Breaks a playlist clip into one clip per channel that plays in it,
    /// each a new pattern on its own track at the same bar. Returns how many
    /// clips it became; 0 if it was left alone (fewer than two channels).
    pub fn split_clip(&mut self, index: usize) -> usize {
        let Some(clip) = self.clips.get(index).cloned() else {
            return 0;
        };
        let Some(source) = self.patterns.get(clip.pattern).cloned() else {
            return 0;
        };
        let channels: Vec<usize> = (0..self.channels.len())
            .filter(|&c| !source.notes(c).is_empty())
            .collect();
        if channels.len() < 2
            || self.patterns.len() + channels.len() > MAX_PATTERNS
            || self.clips.len() + channels.len() > MAX_CLIPS
        {
            return 0;
        }
        self.clips.remove(index);
        let bars = source.ticks() / TICKS_PER_BAR;
        let mut track = clip.track;
        for &channel in &channels {
            let name = format!("{} - {}", source.name, self.channels[channel].name);
            let mut pattern = Pattern::new(name);
            pattern.bars = source.bars;
            *pattern.notes_mut(channel) = source.notes(channel).to_vec();
            self.patterns.push(pattern);
            while track < PLAYLIST_TRACKS - 1 && !self.track_free(track, clip.bar, bars) {
                track += 1;
            }
            self.clips.push(Clip {
                pattern: self.patterns.len() - 1,
                track,
                bar: clip.bar,
            });
        }
        channels.len()
    }

    /// Records a played hit as a one-step note on the step nearest to
    /// `tick`, so it sits in time. A step that already has the note is kept.
    pub fn record_hit(&mut self, pattern: usize, channel: usize, pitch: u8, vel: u8, tick: u32) {
        if channel >= self.channels.len() {
            return;
        }
        let total = self.pattern_ticks(pattern);
        let Some(pattern) = self.patterns.get_mut(pattern) else {
            return;
        };
        let start = (tick + TICKS_PER_STEP / 2) / TICKS_PER_STEP * TICKS_PER_STEP % total;
        let notes = pattern.notes_mut(channel);
        let taken = notes.iter().any(|n| n.start == start && n.pitch == pitch);
        if taken || notes.len() >= MAX_NOTES_PER_CHANNEL {
            return;
        }
        notes.push(Note {
            start,
            len: TICKS_PER_STEP,
            pitch: pitch.min(127),
            vel: vel.clamp(1, 127),
            pan: 0.0,
            slide: false,
        });
    }

    /// The place in the colour palette a channel takes: the one picked for
    /// it, or else its position in the rack.
    pub fn channel_colour(&self, channel: usize) -> usize {
        self.channels
            .get(channel)
            .and_then(|c| c.colour)
            .unwrap_or(channel)
    }

    /// The channel a pattern is coloured after on the playlist: the first
    /// one with notes in it.
    pub fn pattern_channel(&self, pattern: usize) -> Option<usize> {
        let pattern = self.patterns.get(pattern)?;
        (0..self.channels.len()).find(|&c| !pattern.notes(c).is_empty())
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

    /// The colour each mixer track shows: that of the rack channels whose
    /// sound reaches it, directly or through other inserts playing into it.
    pub fn track_colours(&self) -> Vec<TrackColour> {
        let mut colours = vec![TrackColour::Unused; self.mixer.len()];
        for (channel, settings) in self.channels.iter().enumerate() {
            let place = self.channel_colour(channel);
            let mut track = settings.mixer_track.min(self.mixer.len().saturating_sub(1));
            // Follow the sound to the master; routing never loops, but stop anyway.
            for _ in 0..=self.mixer.len() {
                if let Some(colour) = colours.get_mut(track) {
                    *colour = colour.with(place);
                }
                if track == 0 {
                    break;
                }
                track = self.mixer.get(track).map_or(0, |t| t.output);
            }
        }
        colours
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
        self.shift_automation(index, false);
        self.shift_duck_sources(index, false);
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
        self.shift_automation(index + 1, true);
        self.shift_duck_sources(index + 1, true);
        for pattern in &mut self.patterns {
            let notes = pattern.notes(index).to_vec();
            pattern.notes_mut(index);
            pattern.notes.insert(index + 1, notes);
        }
        Some(index + 1)
    }

    /// Keeps every ducker triggered by the same channel after a channel at
    /// `index` was removed or inserted.
    fn shift_duck_sources(&mut self, index: usize, inserted: bool) {
        for track in &mut self.mixer {
            track.fx.duck.channel_moved(index, inserted);
        }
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
        self.live.pattern_removed(index);
    }

    pub fn pattern_ticks(&self, pattern: usize) -> u32 {
        self.patterns
            .get(pattern)
            .map_or(TICKS_PER_BAR, Pattern::ticks)
    }

    /// Length of the arrangement in whole bars: the end of the last pattern,
    /// recording or automation clip, or four bars when the playlist is empty.
    pub fn song_ticks(&self) -> u32 {
        let patterns = self
            .clips
            .iter()
            .map(|c| c.bar * TICKS_PER_BAR + self.pattern_ticks(c.pattern));
        let curves = self
            .automation
            .iter()
            .map(|c| c.bar * TICKS_PER_BAR + c.ticks());
        let audio = self
            .audio
            .iter()
            .map(|c| c.end().next_multiple_of(TICKS_PER_BAR));
        patterns
            .chain(curves)
            .chain(audio)
            .max()
            .unwrap_or(4 * TICKS_PER_BAR)
    }

    pub fn step_on(&self, pattern: usize, channel: usize, step: u32) -> bool {
        let range = step_range(step);
        self.patterns
            .get(pattern)
            .is_some_and(|p| p.notes(channel).iter().any(|n| range.contains(&n.start)))
    }

    /// Turns a step on or off, whatever it was, as painting does.
    pub fn set_step(&mut self, pattern: usize, channel: usize, step: u32, on: bool) {
        if self.step_on(pattern, channel, step) != on {
            self.toggle_step(pattern, channel, step);
        }
    }

    /// Turns a step into a roll of `count` even hits (a hat roll); 1 puts
    /// back a single hit.
    pub fn roll_step(
        &mut self,
        pattern: usize,
        channel: usize,
        step: u32,
        count: u32,
        ramp: crate::groove::Ramp,
    ) {
        if channel >= self.channels.len() {
            return;
        }
        let Some(pattern) = self.patterns.get_mut(pattern) else {
            return;
        };
        let notes = pattern.notes_mut(channel);
        *notes = crate::groove::rolled(notes, step, count, ramp);
    }

    /// How many hits start in a step: 2 or more is a roll.
    pub fn step_hits(&self, pattern: usize, channel: usize, step: u32) -> usize {
        self.patterns
            .get(pattern)
            .map_or(0, |p| crate::groove::hits_in_step(p.notes(channel), step))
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
                pan: 0.0,
                slide: false,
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
        self.live.sanitize(self.patterns.len());
        self.voice.sanitize(self.mixer.len());
        self.guitar.sanitize(self.mixer.len());
        self.track_names.truncate(PLAYLIST_TRACKS);
        let names = self
            .track_names
            .iter_mut()
            .chain(self.patterns.iter_mut().map(|p| &mut p.name))
            .chain(self.channels.iter_mut().map(|c| &mut c.name))
            .chain(self.mixer.iter_mut().map(|t| &mut t.name));
        for name in names {
            if name.chars().count() > MAX_NAME_LEN {
                *name = name.chars().take(MAX_NAME_LEN).collect();
            }
        }
        let channel_count = self.channels.len().min(MAX_CHANNELS);
        for track in &mut self.mixer {
            track.volume = finite_or(track.volume, 0.8).clamp(0.0, 1.25);
            track.pan = finite_or(track.pan, 0.0).clamp(-1.0, 1.0);
            sanitize_fx(&mut track.fx);
            track.fx.duck.sanitize(channel_count);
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
            pattern.swing = finite_or(pattern.swing, 0.0).clamp(0.0, 1.0);
            pattern.notes.truncate(channel_count);
            for notes in &mut pattern.notes {
                notes.truncate(MAX_NOTES_PER_CHANNEL);
                for note in notes.iter_mut() {
                    note.pitch = note.pitch.min(127);
                    note.vel = note.vel.clamp(1, 127);
                    note.pan = finite_or(note.pan, 0.0).clamp(-1.0, 1.0);
                    note.start = note.start.min(max_ticks - 1);
                    note.len = note.len.clamp(1, max_ticks);
                }
            }
        }
        for channel in &mut self.channels {
            channel.volume = finite_or(channel.volume, 0.8).clamp(0.0, 1.25);
            channel.pan = finite_or(channel.pan, 0.0).clamp(-1.0, 1.0);
            channel.mixer_track = channel.mixer_track.min(self.mixer.len() - 1);
            channel.arp.sanitize();
            match &mut channel.instrument {
                Instrument::Synth(s) => sanitize_synth(s),
                Instrument::Bass(b) => sanitize_bass(b),
                Instrument::Sampler(s) => sanitize_sampler(s),
                Instrument::Plugin(_) => {}
            }
        }
        crate::plugin::sanitize(
            self.channels
                .iter_mut()
                .filter_map(|c| match &mut c.instrument {
                    Instrument::Plugin(plugin) => Some(plugin),
                    _ => None,
                }),
        );
        let pattern_count = self.patterns.len();
        self.clips
            .retain(|c| c.pattern < pattern_count && c.track < PLAYLIST_TRACKS && c.bar < 10_000);
        self.key.sanitize();
        self.sanitize_audio();
        self.sanitize_automation();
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
    for band in &mut fx.eq.bands {
        band.freq = finite_or(band.freq, 1_000.0).clamp(EQ_MIN_FREQ, EQ_MAX_FREQ);
        band.gain = finite_or(band.gain, 0.0).clamp(-EQ_MAX_GAIN, EQ_MAX_GAIN);
        band.q = finite_or(band.q, 1.0).clamp(EQ_MIN_Q, EQ_MAX_Q);
    }
    fx.filter.cutoff = finite_or(fx.filter.cutoff, 2000.0).clamp(20.0, 20_000.0);
    fx.filter.resonance = finite_or(fx.filter.resonance, 0.2).clamp(0.0, 1.0);
    let amp = &mut fx.amp;
    amp.gate = finite_or(amp.gate, -70.0).clamp(AMP_GATE_OFF, AMP_GATE_MAX);
    amp.boost = finite_or(amp.boost, 0.0).clamp(0.0, 1.0);
    amp.gain = finite_or(amp.gain, 0.5).clamp(0.0, 1.0);
    for tone in [&mut amp.bass, &mut amp.mid, &mut amp.treble] {
        *tone = finite_or(*tone, 0.0).clamp(-AMP_TONE_RANGE, AMP_TONE_RANGE);
    }
    amp.presence = finite_or(amp.presence, 0.4).clamp(0.0, 1.0);
    amp.level = finite_or(amp.level, -6.0).clamp(AMP_LEVEL_MIN, AMP_LEVEL_MAX);
    fx.crush.bits = finite_or(fx.crush.bits, 8.0).clamp(CRUSH_MIN_BITS, CRUSH_MAX_BITS);
    fx.crush.rate = finite_or(fx.crush.rate, 11_025.0).clamp(CRUSH_MIN_RATE, CRUSH_MAX_RATE);
    fx.crush.mix = finite_or(fx.crush.mix, 1.0).clamp(0.0, 1.0);
    fx.delay.steps = fx.delay.steps.clamp(1, 16);
    fx.delay.feedback = finite_or(fx.delay.feedback, 0.35).clamp(0.0, 0.9);
    fx.delay.mix = finite_or(fx.delay.mix, 0.3).clamp(0.0, 1.0);
    fx.reverb.size = finite_or(fx.reverb.size, 0.6).clamp(0.0, 1.0);
    fx.reverb.damp = finite_or(fx.reverb.damp, 0.5).clamp(0.0, 1.0);
    fx.reverb.mix = finite_or(fx.reverb.mix, 0.25).clamp(0.0, 1.0);
    fx.saturate.sanitize();
    fx.ott.sanitize();
    fx.limiter.sanitize();
}

fn sanitize_sampler(s: &mut SamplerParams) {
    s.root = s.root.min(127);
    s.tune = finite_or(s.tune, 0.0).clamp(-SAMPLER_MAX_TUNE, SAMPLER_MAX_TUNE);
    s.start = finite_or(s.start, 0.0).clamp(0.0, 0.99);
    s.attack = finite_or(s.attack, 0.0).clamp(0.0, SAMPLER_MAX_ATTACK);
    s.decay = finite_or(s.decay, 0.0).clamp(0.0, SAMPLER_MAX_DECAY);
    s.release = finite_or(s.release, 0.05).clamp(0.001, SAMPLER_MAX_RELEASE);
    s.cut = s.cut.min(CUT_GROUPS);
    s.glide = finite_or(s.glide, 0.0).clamp(0.0, SAMPLER_MAX_GLIDE);
    s.follow_bpm = crate::audio_clip::tidy_follow(s.follow_bpm);
    s.slices = crate::audio_clip::tidy_slices(&s.slices);
    s.mods.sanitize();
}

fn sanitize_bass(b: &mut BassParams) {
    b.sub = finite_or(b.sub, 0.6).clamp(0.0, 1.0);
    b.reese = finite_or(b.reese, 0.0).clamp(0.0, 1.0);
    b.detune = finite_or(b.detune, 14.0).clamp(0.0, BASS_MAX_DETUNE);
    b.cutoff = finite_or(b.cutoff, 280.0).clamp(20.0, 20_000.0);
    b.resonance = finite_or(b.resonance, 0.45).clamp(0.0, 1.0);
    b.env_amount = finite_or(b.env_amount, 3.0).clamp(0.0, BASS_MAX_ENV_OCTAVES);
    b.env_decay = finite_or(b.env_decay, 0.22).clamp(0.005, 5.0);
    b.drive = finite_or(b.drive, 0.3).clamp(0.0, 1.0);
    b.glide = finite_or(b.glide, 0.06).clamp(0.0, BASS_MAX_GLIDE);
    b.attack = finite_or(b.attack, 0.002).clamp(0.001, 5.0);
    b.decay = finite_or(b.decay, 0.3).clamp(0.001, 5.0);
    b.sustain = finite_or(b.sustain, 0.8).clamp(0.0, 1.0);
    b.release = finite_or(b.release, 0.08).clamp(0.001, 5.0);
    b.unison.sanitize();
    b.mods.sanitize();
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
    s.unison.sanitize();
    s.mods.sanitize();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routed(tracks: &[usize]) -> Project {
        let mut p = Project::new();
        for (i, &track) in tracks.iter().enumerate() {
            p.add_channel(Channel::sampler(format!("C{i}"), None));
            p.channels[i].mixer_track = track;
            p.channels[i].colour = Some(i);
        }
        p
    }

    #[test]
    fn an_insert_with_nothing_playing_into_it_is_unused() {
        let p = routed(&[1]);
        let colours = p.track_colours();
        assert_eq!(colours[2], TrackColour::Unused);
        assert_eq!(colours[1], TrackColour::One(0));
    }

    #[test]
    fn channels_of_different_colours_on_one_insert_mix_to_white() {
        let mut p = routed(&[1, 1]);
        assert_eq!(p.track_colours()[1], TrackColour::Mixed);
        p.channels[1].colour = Some(0);
        assert_eq!(p.track_colours()[1], TrackColour::One(0), "same colour");
    }

    #[test]
    fn an_insert_takes_the_colours_of_the_inserts_playing_into_it() {
        let mut p = routed(&[1, 3]);
        p.route_track(1, 2);
        let colours = p.track_colours();
        assert_eq!(colours[2], TrackColour::One(0), "the bus gets channel 0");
        assert_eq!(colours[0], TrackColour::Mixed, "the master hears both");
    }

    #[test]
    fn a_rolled_step_counts_its_hits_and_stays_lit() {
        let mut p = Project::new();
        p.add_channel(Channel::sampler("Hat", None));
        p.roll_step(0, 0, 4, 3, crate::groove::Ramp::Flat);
        assert_eq!(p.step_hits(0, 0, 4), 3);
        assert!(p.step_on(0, 0, 4));
        p.toggle_step(0, 0, 4);
        assert_eq!(p.step_hits(0, 0, 4), 0, "a click clears the whole roll");
        p.roll_step(0, 5, 4, 3, crate::groove::Ramp::Flat);
        assert_eq!(p.step_hits(0, 5, 4), 0, "no such channel");
    }

    #[test]
    fn a_ducker_keeps_its_kick_when_channels_come_and_go() {
        let mut p = Project::new();
        for name in ["Hat", "Kick", "Bass"] {
            p.add_channel(Channel::sampler(name, None));
        }
        p.mixer[2].fx.duck.source = Some(1);
        p.remove_channel(0);
        assert_eq!(p.mixer[2].fx.duck.source, Some(0));
        p.clone_channel(0);
        assert_eq!(p.mixer[2].fx.duck.source, Some(0), "the copy goes after it");
        p.remove_channel(0);
        p.remove_channel(0);
        assert_eq!(p.mixer[2].fx.duck.source, None);
    }

    #[test]
    fn a_new_project_limits_its_master_only() {
        let p = Project::new();
        assert!(p.mixer[0].fx.limiter.on);
        assert!(p.mixer[1..].iter().all(|t| !t.fx.limiter.on));
    }

    #[test]
    fn older_projects_load_with_the_new_settings_at_rest() {
        let mut p = Project::new();
        p.add_channel(Channel::sampler("Kick", None));
        let mut json: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        let sampler = &mut json["channels"][0]["instrument"]["Sampler"];
        for key in [
            "tune", "start", "reverse", "attack", "decay", "release", "cut", "mono",
        ] {
            sampler.as_object_mut().unwrap().remove(key);
        }
        json["patterns"][0].as_object_mut().unwrap().remove("swing");
        json["mixer"][0]["fx"]
            .as_object_mut()
            .unwrap()
            .remove("limiter");
        let loaded = Project::from_json(&json.to_string()).unwrap();
        let Instrument::Sampler(s) = &loaded.channels[0].instrument else {
            panic!("not a sampler");
        };
        assert_eq!(*s, SamplerParams::default());
        assert_eq!(loaded.patterns[0].swing, 0.0);
        assert!(!loaded.mixer[0].fx.limiter.on, "old songs keep their sound");
    }

    #[test]
    fn sanitize_clamps_the_sampler_and_swing() {
        let mut p = Project::new();
        p.add_channel(Channel::sampler("Kick", None));
        if let Instrument::Sampler(s) = &mut p.channels[0].instrument {
            s.tune = 99.0;
            s.start = 2.0;
            s.decay = f32::NAN;
            s.cut = 40;
        }
        p.patterns[0].swing = -1.0;
        p.sanitize();
        let Instrument::Sampler(s) = &p.channels[0].instrument else {
            panic!("not a sampler");
        };
        assert_eq!(s.tune, SAMPLER_MAX_TUNE);
        assert!(s.start < 1.0);
        assert_eq!(s.decay, 0.0);
        assert_eq!(s.cut, CUT_GROUPS);
        assert_eq!(p.patterns[0].swing, 0.0);
    }

    #[test]
    fn set_step_turns_a_step_on_or_off_whatever_it_was() {
        let mut p = Project::new();
        p.add_channel(Channel::sampler("Kick", None));
        p.set_step(0, 0, 3, true);
        p.set_step(0, 0, 3, true);
        assert!(p.step_on(0, 0, 3), "painting over a lit step keeps it lit");
        p.set_step(0, 0, 3, false);
        p.set_step(0, 0, 3, false);
        assert!(!p.step_on(0, 0, 3));
    }

    #[test]
    fn amp_presets_are_on_and_already_within_range() {
        for (name, amp) in AmpFx::presets() {
            let mut fx = TrackFx {
                amp: amp.clone(),
                ..TrackFx::default()
            };
            sanitize_fx(&mut fx);
            assert!(amp.on, "{name} is off");
            assert_eq!(fx.amp, amp, "{name} has values out of range");
        }
    }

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
            pan: 0.0,
            slide: false,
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

    #[test]
    fn split_clip_gives_each_channel_its_own_pattern_and_track() {
        let mut p = two_channel_project();
        p.toggle_step(0, 0, 0);
        p.toggle_step(0, 1, 4);
        p.clips.push(Clip {
            pattern: 0,
            track: 0,
            bar: 2,
        });
        p.clips.push(Clip {
            pattern: 0,
            track: 1,
            bar: 2,
        });
        assert_eq!(p.split_clip(0), 2);
        assert_eq!(p.patterns.len(), 3);
        assert_eq!(p.clips.len(), 3);
        let tracks: Vec<usize> = p.clips[1..].iter().map(|c| c.track).collect();
        assert_eq!(tracks, [0, 2], "the taken track is skipped");
        assert!(p.clips[1..].iter().all(|c| c.bar == 2));
        assert_eq!(p.patterns[1].notes(0).len(), 1);
        assert!(p.patterns[1].notes(1).is_empty());
        assert_eq!(p.patterns[2].notes(1).len(), 1);
        assert_eq!(p.pattern_channel(2), Some(1));
    }

    #[test]
    fn split_clip_leaves_a_one_channel_pattern_alone() {
        let mut p = two_channel_project();
        p.toggle_step(0, 0, 0);
        p.clips.push(Clip {
            pattern: 0,
            track: 0,
            bar: 0,
        });
        assert_eq!(p.split_clip(0), 0);
        assert_eq!(p.split_clip(9), 0);
        assert_eq!((p.clips.len(), p.patterns.len()), (1, 1));
    }

    #[test]
    fn recorded_hits_land_on_the_nearest_step_once() {
        let mut p = two_channel_project();
        p.record_hit(0, 0, 60, 100, TICKS_PER_STEP * 3 + TICKS_PER_STEP / 2 + 1);
        p.record_hit(0, 0, 60, 90, TICKS_PER_STEP * 4 - 1);
        p.record_hit(0, 0, 60, 90, TICKS_PER_BAR - 1);
        p.record_hit(0, 7, 60, 90, 0);
        assert!(p.step_on(0, 0, 4));
        assert!(p.step_on(0, 0, 0), "a hit just before the loop point wraps");
        assert_eq!(p.patterns[0].notes(0).len(), 2);
    }

    #[test]
    fn tracks_and_channel_colours_have_defaults_until_set() {
        let mut p = two_channel_project();
        assert_eq!(p.track_name(2), "Track 3");
        p.set_track_name(2, "Drums");
        p.set_track_name(PLAYLIST_TRACKS, "nowhere");
        assert_eq!(p.track_name(2), "Drums");
        p.set_track_name(2, "  ");
        assert_eq!(p.track_name(2), "Track 3");
        assert_eq!(p.channel_colour(1), 1);
        p.channels[1].colour = Some(5);
        assert_eq!(p.channel_colour(1), 5);
    }

    #[test]
    fn sanitize_shortens_names_from_a_loaded_file() {
        let mut p = two_channel_project();
        let long = "x".repeat(5_000);
        p.set_track_name(0, "ok");
        p.track_names.push(long.clone());
        p.patterns[0].name = long.clone();
        p.channels[0].name = long.clone();
        p.mixer[1].name = long;
        p.sanitize();
        assert_eq!(p.track_names[1].len(), MAX_NAME_LEN);
        assert_eq!(p.patterns[0].name.len(), MAX_NAME_LEN);
        assert_eq!(p.channels[0].name.len(), MAX_NAME_LEN);
        assert_eq!(p.mixer[1].name.len(), MAX_NAME_LEN);
        assert_eq!(p.track_names[0], "ok");
    }

    #[test]
    fn the_song_runs_to_the_end_of_its_last_automation_clip() {
        let mut p = two_channel_project();
        p.automate(crate::AutoTarget::ChannelVolume(0));
        p.automation[0].bar = 6;
        assert_eq!(p.song_ticks(), 10 * TICKS_PER_BAR);
    }
}

//! Automation: clips on the arrangement that move a knob or flip a switch
//! as the song plays.

use crate::model::*;
use crate::params::{BassParam, FxParam, SamplerParam, SynthParam};
use serde::{Deserialize, Serialize};

pub const MAX_AUTOMATION_CLIPS: usize = 64;
pub const MAX_AUTOMATION_POINTS: usize = 256;
pub const MAX_AUTOMATION_BARS: u32 = 1000;
const VOLUME_MAX: f32 = 1.25;
const CUTOFF_RANGE: (f32, f32) = (40.0, 18_000.0);

/// A knob or switch that can be automated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoTarget {
    ChannelVolume(usize),
    ChannelPan(usize),
    /// A channel's on/off light: on is audible.
    ChannelOn(usize),
    SynthCutoff(usize),
    SynthResonance(usize),
    MixerVolume(usize),
    MixerPan(usize),
    MixerOn(usize),
    Synth(usize, SynthParam),
    Bass(usize, BassParam),
    Sampler(usize, SamplerParam),
    /// A mixer track's effect.
    Fx(usize, FxParam),
}

impl AutoTarget {
    /// Switches snap to on or off instead of moving smoothly.
    pub fn is_switch(self) -> bool {
        match self {
            AutoTarget::ChannelOn(_) | AutoTarget::MixerOn(_) => true,
            AutoTarget::Sampler(_, param) => param.is_switch(),
            AutoTarget::Fx(_, param) => param.is_switch(),
            _ => false,
        }
    }

    /// The rack channel this target belongs to, if it is a channel control.
    pub fn channel(self) -> Option<usize> {
        match self {
            AutoTarget::ChannelVolume(c)
            | AutoTarget::ChannelPan(c)
            | AutoTarget::ChannelOn(c)
            | AutoTarget::SynthCutoff(c)
            | AutoTarget::SynthResonance(c)
            | AutoTarget::Synth(c, _)
            | AutoTarget::Bass(c, _)
            | AutoTarget::Sampler(c, _) => Some(c),
            AutoTarget::MixerVolume(_)
            | AutoTarget::MixerPan(_)
            | AutoTarget::MixerOn(_)
            | AutoTarget::Fx(..) => None,
        }
    }

    fn with_channel(self, channel: usize) -> Self {
        match self {
            AutoTarget::ChannelVolume(_) => AutoTarget::ChannelVolume(channel),
            AutoTarget::ChannelPan(_) => AutoTarget::ChannelPan(channel),
            AutoTarget::ChannelOn(_) => AutoTarget::ChannelOn(channel),
            AutoTarget::SynthCutoff(_) => AutoTarget::SynthCutoff(channel),
            AutoTarget::SynthResonance(_) => AutoTarget::SynthResonance(channel),
            AutoTarget::Synth(_, param) => AutoTarget::Synth(channel, param),
            AutoTarget::Bass(_, param) => AutoTarget::Bass(channel, param),
            AutoTarget::Sampler(_, param) => AutoTarget::Sampler(channel, param),
            mixer => mixer,
        }
    }

    fn control(self) -> &'static str {
        match self {
            AutoTarget::ChannelVolume(_) | AutoTarget::MixerVolume(_) => "volume",
            AutoTarget::ChannelPan(_) | AutoTarget::MixerPan(_) => "pan",
            AutoTarget::ChannelOn(_) | AutoTarget::MixerOn(_) => "on/off",
            AutoTarget::SynthCutoff(_) => "cutoff",
            AutoTarget::SynthResonance(_) => "resonance",
            AutoTarget::Synth(_, param) => param.label(),
            AutoTarget::Bass(_, param) => param.label(),
            AutoTarget::Sampler(_, param) => param.label(),
            AutoTarget::Fx(_, param) => param.label(),
        }
    }
}

/// A point on an automation curve.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoPoint {
    /// Ticks from the start of the clip.
    pub tick: u32,
    /// Where the control sits, from 0 (lowest) to 1 (highest).
    pub value: f32,
}

/// An automation curve placed on the playlist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutomationClip {
    pub target: AutoTarget,
    pub track: usize,
    /// Start, in bars.
    pub bar: u32,
    /// Length, in bars.
    pub bars: u32,
    /// The curve, in time order.
    pub points: Vec<AutoPoint>,
}

impl AutomationClip {
    pub fn ticks(&self) -> u32 {
        self.bars.clamp(1, MAX_AUTOMATION_BARS) * TICKS_PER_BAR
    }

    /// The curve's value at a point in the song, in ticks. Nothing before
    /// the clip starts; after it ends the last value holds.
    pub fn value_at(&self, song_tick: f64) -> Option<f32> {
        let tick = song_tick - f64::from(self.bar) * f64::from(TICKS_PER_BAR);
        if tick < 0.0 {
            return None;
        }
        let after = self
            .points
            .iter()
            .position(|p| f64::from(p.tick) > tick)
            .unwrap_or(self.points.len());
        let before = after.checked_sub(1).and_then(|i| self.points.get(i));
        match (before, self.points.get(after)) {
            (Some(a), Some(b)) => {
                let span = f64::from(b.tick - a.tick).max(1.0);
                let along = ((tick - f64::from(a.tick)) / span) as f32;
                Some(a.value + (b.value - a.value) * along)
            }
            (Some(only), None) | (None, Some(only)) => Some(only.value),
            (None, None) => None,
        }
    }

    /// Changes the clip's length, pulling in any points left past its end.
    pub fn resize(&mut self, bars: u32) {
        self.bars = bars.clamp(1, MAX_AUTOMATION_BARS);
        let end = self.ticks();
        for point in &mut self.points {
            point.tick = point.tick.min(end);
        }
    }

    /// Adds a point, keeping the curve in time order. Returns its index.
    pub fn add_point(&mut self, tick: u32, value: f32) -> Option<usize> {
        if self.points.len() >= MAX_AUTOMATION_POINTS {
            return None;
        }
        let tick = tick.min(self.ticks());
        let index = self.points.partition_point(|p| p.tick <= tick);
        let value = value.clamp(0.0, 1.0);
        self.points.insert(index, AutoPoint { tick, value });
        Some(index)
    }

    /// Moves a point, which stays between its neighbours.
    pub fn move_point(&mut self, index: usize, tick: u32, value: f32) {
        let earliest = index
            .checked_sub(1)
            .and_then(|i| self.points.get(i))
            .map_or(0, |p| p.tick);
        let latest = self.points.get(index + 1).map_or(self.ticks(), |p| p.tick);
        if let Some(point) = self.points.get_mut(index) {
            point.tick = tick.clamp(earliest, latest.max(earliest));
            point.value = value.clamp(0.0, 1.0);
        }
    }
}

impl Project {
    /// Where a control sits now, from 0 to 1. `None` if it does not exist.
    pub fn auto_value(&self, target: AutoTarget) -> Option<f32> {
        let synth = |channel: usize| match &self.channels.get(channel)?.instrument {
            Instrument::Synth(synth) => Some(synth),
            Instrument::Sampler(_) | Instrument::Bass(_) | Instrument::Plugin(_) => None,
        };
        let switch = |on: bool| if on { 1.0 } else { 0.0 };
        Some(match target {
            AutoTarget::ChannelVolume(c) => self.channels.get(c)?.volume / VOLUME_MAX,
            AutoTarget::ChannelPan(c) => (self.channels.get(c)?.pan + 1.0) / 2.0,
            AutoTarget::ChannelOn(c) => switch(!self.channels.get(c)?.mute),
            AutoTarget::SynthCutoff(c) => {
                (synth(c)?.cutoff / CUTOFF_RANGE.0).ln() / (CUTOFF_RANGE.1 / CUTOFF_RANGE.0).ln()
            }
            AutoTarget::SynthResonance(c) => synth(c)?.resonance,
            AutoTarget::MixerVolume(t) => self.mixer.get(t)?.volume / VOLUME_MAX,
            AutoTarget::MixerPan(t) => (self.mixer.get(t)?.pan + 1.0) / 2.0,
            AutoTarget::MixerOn(t) => switch(!self.mixer.get(t)?.mute),
            AutoTarget::Synth(c, param) => param.position(synth(c)?),
            AutoTarget::Bass(c, param) => match &self.channels.get(c)?.instrument {
                Instrument::Bass(bass) => param.position(bass),
                _ => return None,
            },
            AutoTarget::Sampler(c, param) => match &self.channels.get(c)?.instrument {
                Instrument::Sampler(sampler) => param.position(sampler),
                _ => return None,
            },
            AutoTarget::Fx(t, param) => param.position(&self.mixer.get(t)?.fx),
        })
    }

    /// Moves a control to a position from 0 to 1. Ignored if it does not exist.
    pub fn set_auto_value(&mut self, target: AutoTarget, value: f32) {
        let value = value.clamp(0.0, 1.0);
        let on = value >= 0.5;
        match target {
            AutoTarget::ChannelVolume(c) => {
                if let Some(channel) = self.channels.get_mut(c) {
                    channel.volume = value * VOLUME_MAX;
                }
            }
            AutoTarget::ChannelPan(c) => {
                if let Some(channel) = self.channels.get_mut(c) {
                    channel.pan = value * 2.0 - 1.0;
                }
            }
            AutoTarget::ChannelOn(c) => {
                if let Some(channel) = self.channels.get_mut(c) {
                    channel.mute = !on;
                }
            }
            AutoTarget::SynthCutoff(c) | AutoTarget::SynthResonance(c) => {
                let Some(Instrument::Synth(synth)) =
                    self.channels.get_mut(c).map(|c| &mut c.instrument)
                else {
                    return;
                };
                if matches!(target, AutoTarget::SynthCutoff(_)) {
                    synth.cutoff = CUTOFF_RANGE.0 * (CUTOFF_RANGE.1 / CUTOFF_RANGE.0).powf(value);
                } else {
                    synth.resonance = value;
                }
            }
            AutoTarget::MixerVolume(t) => {
                if let Some(track) = self.mixer.get_mut(t) {
                    track.volume = value * VOLUME_MAX;
                }
            }
            AutoTarget::MixerPan(t) => {
                if let Some(track) = self.mixer.get_mut(t) {
                    track.pan = value * 2.0 - 1.0;
                }
            }
            AutoTarget::MixerOn(t) => {
                if let Some(track) = self.mixer.get_mut(t) {
                    track.mute = !on;
                }
            }
            AutoTarget::Synth(c, param) => {
                if let Some(Instrument::Synth(synth)) = self.instrument_mut(c) {
                    param.set_position(synth, value);
                }
            }
            AutoTarget::Bass(c, param) => {
                if let Some(Instrument::Bass(bass)) = self.instrument_mut(c) {
                    param.set_position(bass, value);
                }
            }
            AutoTarget::Sampler(c, param) => {
                if let Some(Instrument::Sampler(sampler)) = self.instrument_mut(c) {
                    param.set_position(sampler, value);
                }
            }
            AutoTarget::Fx(t, param) => {
                if let Some(track) = self.mixer.get_mut(t) {
                    param.set_position(&mut track.fx, value);
                }
            }
        }
    }

    fn instrument_mut(&mut self, channel: usize) -> Option<&mut Instrument> {
        self.channels.get_mut(channel).map(|c| &mut c.instrument)
    }

    /// What an automation clip is called on the arrangement, like "Kick volume".
    pub fn auto_label(&self, target: AutoTarget) -> String {
        let owner = match target.channel() {
            Some(channel) => self.channels.get(channel).map(|c| c.name.as_str()),
            None => match target {
                AutoTarget::MixerVolume(t)
                | AutoTarget::MixerPan(t)
                | AutoTarget::MixerOn(t)
                | AutoTarget::Fx(t, _) => self.mixer.get(t).map(|t| t.name.as_str()),
                _ => None,
            },
        };
        format!("{} {}", owner.unwrap_or("?"), target.control())
    }

    /// Gives a control an automation clip on the arrangement, holding its
    /// current position for the length of the song, and returns the clip's
    /// index. A control that already has one keeps it.
    pub fn automate(&mut self, target: AutoTarget) -> Option<usize> {
        if let Some(existing) = self.automation.iter().position(|c| c.target == target) {
            return Some(existing);
        }
        let value = self.auto_value(target)?.clamp(0.0, 1.0);
        if self.automation.len() >= MAX_AUTOMATION_CLIPS {
            return None;
        }
        let used = |track: usize| {
            self.clips.iter().any(|c| c.track == track)
                || self.audio.iter().any(|c| c.track == track)
                || self.automation.iter().any(|c| c.track == track)
        };
        let track = (0..PLAYLIST_TRACKS)
            .find(|&t| !used(t))
            .unwrap_or(PLAYLIST_TRACKS - 1);
        let bars = (self.song_ticks() / TICKS_PER_BAR).clamp(1, MAX_AUTOMATION_BARS);
        self.automation.push(AutomationClip {
            target,
            track,
            bar: 0,
            bars,
            points: vec![
                AutoPoint { tick: 0, value },
                AutoPoint {
                    tick: bars * TICKS_PER_BAR,
                    value,
                },
            ],
        });
        Some(self.automation.len() - 1)
    }

    /// Moves every automated control to where its curve puts it at a point
    /// in the song. Later clips win where two drive the same control.
    pub fn apply_automation(&mut self, song_tick: f64) {
        for index in 0..self.automation.len() {
            let clip = &self.automation[index];
            if let Some(value) = clip.value_at(song_tick) {
                let target = clip.target;
                self.set_auto_value(target, value);
            }
        }
    }

    /// Keeps automation pointing at the right channels after one is removed
    /// (`inserted` false) or inserted (`inserted` true) at `index`.
    pub(crate) fn shift_automation(&mut self, index: usize, inserted: bool) {
        if !inserted {
            self.automation
                .retain(|clip| clip.target.channel() != Some(index));
        }
        for clip in &mut self.automation {
            let Some(channel) = clip.target.channel() else {
                continue;
            };
            if inserted && channel >= index {
                clip.target = clip.target.with_channel(channel + 1);
            } else if !inserted && channel > index {
                clip.target = clip.target.with_channel(channel - 1);
            }
        }
    }

    /// Makes loaded automation safe to use: bounded, ordered, and only for
    /// controls that exist.
    pub(crate) fn sanitize_automation(&mut self) {
        self.automation.truncate(MAX_AUTOMATION_CLIPS);
        let mut clips = std::mem::take(&mut self.automation);
        clips.retain(|clip| self.auto_value(clip.target).is_some());
        for clip in &mut clips {
            clip.track = clip.track.min(PLAYLIST_TRACKS - 1);
            clip.bar = clip.bar.min(10_000);
            clip.bars = clip.bars.clamp(1, MAX_AUTOMATION_BARS);
            clip.points.truncate(MAX_AUTOMATION_POINTS);
            let end = clip.ticks();
            for point in &mut clip.points {
                point.tick = point.tick.min(end);
                point.value = if point.value.is_finite() {
                    point.value.clamp(0.0, 1.0)
                } else {
                    0.0
                };
            }
            clip.points.sort_by_key(|p| p.tick);
        }
        self.automation = clips;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        let mut p = Project::new();
        p.add_channel(Channel::sampler("Kick", None));
        p.add_channel(Channel::synth("Bass"));
        p
    }

    fn ramp() -> AutomationClip {
        AutomationClip {
            target: AutoTarget::ChannelVolume(0),
            track: 0,
            bar: 1,
            bars: 2,
            points: vec![
                AutoPoint {
                    tick: 0,
                    value: 0.0,
                },
                AutoPoint {
                    tick: TICKS_PER_BAR,
                    value: 1.0,
                },
            ],
        }
    }

    #[test]
    fn curve_is_silent_before_the_clip_ramps_inside_and_holds_after() {
        let clip = ramp();
        let bar = f64::from(TICKS_PER_BAR);
        assert_eq!(clip.value_at(0.0), None);
        assert_eq!(clip.value_at(bar), Some(0.0));
        assert_eq!(clip.value_at(bar * 1.5), Some(0.5));
        assert_eq!(clip.value_at(bar * 2.0), Some(1.0));
        assert_eq!(clip.value_at(bar * 50.0), Some(1.0));
    }

    #[test]
    fn points_stay_in_time_order_when_added_and_moved() {
        let mut clip = ramp();
        assert_eq!(clip.add_point(TICKS_PER_BAR / 2, 0.9), Some(1));
        clip.move_point(1, TICKS_PER_BAR * 5, 2.0);
        assert_eq!(clip.points[1].tick, TICKS_PER_BAR);
        assert_eq!(clip.points[1].value, 1.0);
        clip.move_point(1, 0, 0.3);
        assert_eq!(clip.points[1].tick, 0);
    }

    #[test]
    fn controls_round_trip_through_their_zero_to_one_position() {
        let mut p = project();
        let targets = [
            AutoTarget::ChannelVolume(0),
            AutoTarget::ChannelPan(0),
            AutoTarget::SynthCutoff(1),
            AutoTarget::SynthResonance(1),
            AutoTarget::MixerVolume(2),
            AutoTarget::MixerPan(2),
        ];
        for target in targets {
            p.set_auto_value(target, 0.25);
            let value = p.auto_value(target).unwrap();
            assert!((value - 0.25).abs() < 1e-4, "{target:?} gave {value}");
        }
        p.set_auto_value(AutoTarget::ChannelOn(0), 0.2);
        assert!(p.channels[0].mute);
        p.set_auto_value(AutoTarget::MixerOn(1), 0.9);
        assert!(!p.mixer[1].mute);
        assert_eq!(p.auto_value(AutoTarget::SynthCutoff(0)), None);
        assert_eq!(p.auto_value(AutoTarget::ChannelVolume(9)), None);
    }

    #[test]
    fn automating_a_control_adds_one_clip_on_a_free_track() {
        let mut p = project();
        p.clips.push(Clip {
            pattern: 0,
            track: 0,
            bar: 7,
        });
        let index = p.automate(AutoTarget::ChannelVolume(0)).unwrap();
        let clip = &p.automation[index];
        assert_eq!(clip.track, 1);
        assert_eq!(clip.bars, 8);
        assert_eq!(clip.points.len(), 2);
        assert!((clip.points[0].value - 0.8 / 1.25).abs() < 1e-6);
        assert_eq!(p.automate(AutoTarget::ChannelVolume(0)), Some(index));
        assert_eq!(p.automation.len(), 1);
        assert_eq!(p.automate(AutoTarget::SynthCutoff(0)), None);
        assert_eq!(p.auto_label(AutoTarget::ChannelVolume(0)), "Kick volume");
    }

    #[test]
    fn applying_automation_moves_the_control() {
        let mut p = project();
        p.automation.push(ramp());
        p.apply_automation(f64::from(TICKS_PER_BAR) * 1.5);
        assert!((p.channels[0].volume - 0.625).abs() < 1e-5);
        p.channels[0].volume = 0.1;
        p.apply_automation(0.0);
        assert_eq!(p.channels[0].volume, 0.1);
    }

    #[test]
    fn automation_follows_its_channel_when_channels_move() {
        let mut p = project();
        p.automate(AutoTarget::ChannelVolume(0));
        p.automate(AutoTarget::SynthCutoff(1));
        p.automate(AutoTarget::MixerVolume(1));
        p.clone_channel(0);
        assert_eq!(p.automation[1].target, AutoTarget::SynthCutoff(2));
        p.remove_channel(0);
        let targets: Vec<AutoTarget> = p.automation.iter().map(|c| c.target).collect();
        assert_eq!(
            targets,
            [AutoTarget::SynthCutoff(1), AutoTarget::MixerVolume(1)]
        );
    }

    #[test]
    fn instrument_and_effect_settings_can_be_automated() {
        let mut p = project();
        p.add_channel(Channel::bass("Wob"));
        let depth = AutoTarget::Bass(2, BassParam::Lfo1Depth);
        let wet = AutoTarget::Fx(1, FxParam::ReverbMix);
        assert!(p.automate(depth).is_some());
        assert!(p.automate(wet).is_some());
        assert_eq!(p.auto_label(depth), "Wob LFO 1 depth");
        assert_eq!(p.auto_label(wet), "Insert 1 reverb mix");
        assert_eq!(p.automate(AutoTarget::Bass(0, BassParam::Sub)), None);
        let json = p.to_json().unwrap();
        assert!(Project::from_json(&json).unwrap() == p, "saved and loaded");
        p.remove_channel(0);
        assert_eq!(
            p.automation[0].target,
            AutoTarget::Bass(1, BassParam::Lfo1Depth)
        );
        p.remove_channel(1);
        assert_eq!(p.automation.len(), 1, "the effect's curve stays");
    }

    #[test]
    fn sanitize_drops_dead_targets_and_orders_points() {
        let mut p = project();
        let mut clip = ramp();
        clip.points.reverse();
        clip.points[0].value = f32::NAN;
        clip.track = 500;
        p.automation.push(clip);
        let mut dead = ramp();
        dead.target = AutoTarget::ChannelPan(40);
        p.automation.push(dead);
        p.sanitize();
        assert_eq!(p.automation.len(), 1);
        let clip = &p.automation[0];
        assert_eq!(clip.track, PLAYLIST_TRACKS - 1);
        assert!(clip.points[0].tick <= clip.points[1].tick);
        assert!(clip.points.iter().all(|p| (0.0..=1.0).contains(&p.value)));
    }
}

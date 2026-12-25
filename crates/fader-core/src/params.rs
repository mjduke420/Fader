//! Every knob and switch that can be automated, by instrument and effect: its
//! name, its range, and the setting it moves. One line here is all a new
//! setting needs.

use crate::dynamics::*;
use crate::model::*;
use crate::modulation::*;
use serde::{Deserialize, Serialize};

/// How a control's travel maps to its value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Curve {
    Linear,
    /// Even steps in ratio, for frequencies and times.
    Log,
    /// Fine near the bottom, for times that can be 0.
    Cubic,
    Switch,
}

#[derive(Clone, Copy)]
struct Travel {
    lo: f32,
    hi: f32,
    curve: Curve,
}

impl Travel {
    fn position(self, value: f32) -> f32 {
        let along = (value - self.lo) / (self.hi - self.lo);
        match self.curve {
            Curve::Linear | Curve::Switch => along,
            Curve::Log => (value / self.lo).max(1.0).ln() / (self.hi / self.lo).ln(),
            Curve::Cubic => along.max(0.0).cbrt(),
        }
        .clamp(0.0, 1.0)
    }

    fn value(self, position: f32) -> f32 {
        let position = position.clamp(0.0, 1.0);
        match self.curve {
            Curve::Linear => self.lo + (self.hi - self.lo) * position,
            Curve::Log => self.lo * (self.hi / self.lo).powf(position),
            Curve::Cubic => self.lo + (self.hi - self.lo) * position.powi(3),
            Curve::Switch if position >= 0.5 => 1.0,
            Curve::Switch => 0.0,
        }
    }
}

/// A kind of setting that a control can move.
trait Setting {
    fn read(&self) -> f32;
    fn write(&mut self, value: f32);
}

impl Setting for f32 {
    fn read(&self) -> f32 {
        *self
    }
    fn write(&mut self, value: f32) {
        *self = value;
    }
}

impl Setting for bool {
    fn read(&self) -> f32 {
        f32::from(u8::from(*self))
    }
    fn write(&mut self, value: f32) {
        *self = value >= 0.5;
    }
}

macro_rules! whole_number {
    ($($kind:ty),+) => {$(
        impl Setting for $kind {
            fn read(&self) -> f32 {
                *self as f32
            }
            fn write(&mut self, value: f32) {
                *self = value.round() as $kind;
            }
        }
    )+};
}
whole_number!(u8, u32, i32);

macro_rules! params {
    ($(#[$note:meta])* $name:ident of $owner:ident {
        $($id:ident $label:literal $curve:ident $lo:literal .. $hi:expr, [$($field:tt)+];)+
    }) => {
        $(#[$note])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $($id),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$id),+];

            pub fn label(self) -> &'static str {
                match self {
                    $($name::$id => $label),+
                }
            }

            fn travel(self) -> Travel {
                match self {
                    $($name::$id => Travel { lo: $lo, hi: $hi, curve: Curve::$curve }),+
                }
            }

            /// Switches snap to on or off instead of moving smoothly.
            pub fn is_switch(self) -> bool {
                self.travel().curve == Curve::Switch
            }

            /// Where the control sits, from 0 (lowest) to 1 (highest).
            pub fn position(self, owner: &$owner) -> f32 {
                let value = match self {
                    $($name::$id => owner.$($field)+.read()),+
                };
                self.travel().position(value)
            }

            /// Moves the control to a position from 0 to 1.
            pub fn set_position(self, owner: &mut $owner, position: f32) {
                let value = self.travel().value(position);
                match self {
                    $($name::$id => owner.$($field)+.write(value)),+
                }
            }
        }
    };
}

params! {
/// The synth's controls, besides its cutoff and resonance, which have
/// targets of their own from before this list.
SynthParam of SynthParams {
    Osc1Level "osc 1 level" Linear 0.0 .. 1.0, [osc[0].level];
    Osc1Coarse "osc 1 semitones" Linear -48.0 .. 48.0, [osc[0].coarse];
    Osc1Fine "osc 1 cents" Linear -100.0 .. 100.0, [osc[0].fine];
    Osc2Level "osc 2 level" Linear 0.0 .. 1.0, [osc[1].level];
    Osc2Coarse "osc 2 semitones" Linear -48.0 .. 48.0, [osc[1].coarse];
    Osc2Fine "osc 2 cents" Linear -100.0 .. 100.0, [osc[1].fine];
    Osc3Level "osc 3 level" Linear 0.0 .. 1.0, [osc[2].level];
    Osc3Coarse "osc 3 semitones" Linear -48.0 .. 48.0, [osc[2].coarse];
    Osc3Fine "osc 3 cents" Linear -100.0 .. 100.0, [osc[2].fine];
    Attack "attack" Cubic 0.0 .. 10.0, [attack];
    Decay "decay" Cubic 0.0 .. 10.0, [decay];
    Sustain "sustain" Linear 0.0 .. 1.0, [sustain];
    Release "release" Cubic 0.0 .. 10.0, [release];
    UnisonVoices "unison voices" Linear 1.0 .. 7.0, [unison.voices];
    UnisonDetune "unison detune" Linear 0.0 .. UNISON_MAX_DETUNE, [unison.detune];
    UnisonSpread "unison spread" Linear 0.0 .. 1.0, [unison.spread];
    Lfo1Depth "LFO 1 depth" Linear 0.0 .. 1.0, [mods.lfo1.depth];
    Lfo1Division "LFO 1 speed" Linear 0.0 .. 12.0, [mods.lfo1.division];
    Lfo1Hz "LFO 1 rate" Log 0.05 .. LFO_MAX_HZ, [mods.lfo1.hz];
    Lfo2Depth "LFO 2 depth" Linear 0.0 .. 1.0, [mods.lfo2.depth];
    Lfo2Division "LFO 2 speed" Linear 0.0 .. 12.0, [mods.lfo2.division];
    Lfo2Hz "LFO 2 rate" Log 0.05 .. LFO_MAX_HZ, [mods.lfo2.hz];
    PitchAmount "pitch envelope" Linear -48.0 .. PITCH_ENV_MAX, [mods.pitch_env.amount];
    PitchTime "pitch envelope time" Log 0.005 .. PITCH_ENV_MAX_TIME, [mods.pitch_env.time];
}}

params! {
/// The bass synth's controls.
BassParam of BassParams {
    Sub "sub" Linear 0.0 .. 1.0, [sub];
    Reese "reese" Linear 0.0 .. 1.0, [reese];
    Detune "reese detune" Linear 0.0 .. BASS_MAX_DETUNE, [detune];
    Cutoff "cutoff" Log 20.0 .. 20_000.0, [cutoff];
    Resonance "resonance" Linear 0.0 .. 1.0, [resonance];
    EnvAmount "filter envelope" Linear 0.0 .. BASS_MAX_ENV_OCTAVES, [env_amount];
    EnvDecay "filter decay" Log 0.005 .. 5.0, [env_decay];
    Drive "drive" Linear 0.0 .. 1.0, [drive];
    Glide "glide" Cubic 0.0 .. BASS_MAX_GLIDE, [glide];
    Attack "attack" Log 0.001 .. 5.0, [attack];
    Decay "decay" Log 0.001 .. 5.0, [decay];
    Sustain "sustain" Linear 0.0 .. 1.0, [sustain];
    Release "release" Log 0.001 .. 5.0, [release];
    UnisonVoices "unison voices" Linear 1.0 .. 7.0, [unison.voices];
    UnisonDetune "unison detune" Linear 0.0 .. UNISON_MAX_DETUNE, [unison.detune];
    UnisonSpread "unison spread" Linear 0.0 .. 1.0, [unison.spread];
    Lfo1Depth "LFO 1 depth" Linear 0.0 .. 1.0, [mods.lfo1.depth];
    Lfo1Division "LFO 1 speed" Linear 0.0 .. 12.0, [mods.lfo1.division];
    Lfo1Hz "LFO 1 rate" Log 0.05 .. LFO_MAX_HZ, [mods.lfo1.hz];
    Lfo2Depth "LFO 2 depth" Linear 0.0 .. 1.0, [mods.lfo2.depth];
    Lfo2Division "LFO 2 speed" Linear 0.0 .. 12.0, [mods.lfo2.division];
    Lfo2Hz "LFO 2 rate" Log 0.05 .. LFO_MAX_HZ, [mods.lfo2.hz];
    PitchAmount "pitch envelope" Linear -48.0 .. PITCH_ENV_MAX, [mods.pitch_env.amount];
    PitchTime "pitch envelope time" Log 0.005 .. PITCH_ENV_MAX_TIME, [mods.pitch_env.time];
}}

params! {
/// The sampler's controls.
SamplerParam of SamplerParams {
    Tune "tune" Linear -24.0 .. SAMPLER_MAX_TUNE, [tune];
    Start "start" Linear 0.0 .. 0.99, [start];
    Reverse "reverse" Switch 0.0 .. 1.0, [reverse];
    Attack "attack" Cubic 0.0 .. SAMPLER_MAX_ATTACK, [attack];
    Decay "decay" Cubic 0.0 .. SAMPLER_MAX_DECAY, [decay];
    Release "release" Log 0.001 .. SAMPLER_MAX_RELEASE, [release];
    Glide "glide" Cubic 0.0 .. SAMPLER_MAX_GLIDE, [glide];
    Lfo1Depth "LFO 1 depth" Linear 0.0 .. 1.0, [mods.lfo1.depth];
    Lfo1Division "LFO 1 speed" Linear 0.0 .. 12.0, [mods.lfo1.division];
    Lfo1Hz "LFO 1 rate" Log 0.05 .. LFO_MAX_HZ, [mods.lfo1.hz];
    Lfo2Depth "LFO 2 depth" Linear 0.0 .. 1.0, [mods.lfo2.depth];
    Lfo2Division "LFO 2 speed" Linear 0.0 .. 12.0, [mods.lfo2.division];
    Lfo2Hz "LFO 2 rate" Log 0.05 .. LFO_MAX_HZ, [mods.lfo2.hz];
    PitchAmount "pitch envelope" Linear -48.0 .. PITCH_ENV_MAX, [mods.pitch_env.amount];
    PitchTime "pitch envelope time" Log 0.005 .. PITCH_ENV_MAX_TIME, [mods.pitch_env.time];
}}

params! {
/// The controls of a mixer track's effects.
FxParam of TrackFx {
    AmpOn "amp on/off" Switch 0.0 .. 1.0, [amp.on];
    AmpGate "amp gate" Linear -96.0 .. AMP_GATE_MAX, [amp.gate];
    AmpBoost "amp boost" Linear 0.0 .. 1.0, [amp.boost];
    AmpGain "amp gain" Linear 0.0 .. 1.0, [amp.gain];
    AmpBass "amp bass" Linear -12.0 .. AMP_TONE_RANGE, [amp.bass];
    AmpMid "amp mid" Linear -12.0 .. AMP_TONE_RANGE, [amp.mid];
    AmpTreble "amp treble" Linear -12.0 .. AMP_TONE_RANGE, [amp.treble];
    AmpPresence "amp presence" Linear 0.0 .. 1.0, [amp.presence];
    AmpLevel "amp level" Linear -30.0 .. AMP_LEVEL_MAX, [amp.level];
    EqOn "EQ on/off" Switch 0.0 .. 1.0, [eq.on];
    Eq1Freq "EQ 1 frequency" Log 20.0 .. EQ_MAX_FREQ, [eq.bands[0].freq];
    Eq1Gain "EQ 1 gain" Linear -18.0 .. EQ_MAX_GAIN, [eq.bands[0].gain];
    Eq1Q "EQ 1 width" Log 0.3 .. EQ_MAX_Q, [eq.bands[0].q];
    Eq2Freq "EQ 2 frequency" Log 20.0 .. EQ_MAX_FREQ, [eq.bands[1].freq];
    Eq2Gain "EQ 2 gain" Linear -18.0 .. EQ_MAX_GAIN, [eq.bands[1].gain];
    Eq2Q "EQ 2 width" Log 0.3 .. EQ_MAX_Q, [eq.bands[1].q];
    Eq3Freq "EQ 3 frequency" Log 20.0 .. EQ_MAX_FREQ, [eq.bands[2].freq];
    Eq3Gain "EQ 3 gain" Linear -18.0 .. EQ_MAX_GAIN, [eq.bands[2].gain];
    Eq3Q "EQ 3 width" Log 0.3 .. EQ_MAX_Q, [eq.bands[2].q];
    Eq4Freq "EQ 4 frequency" Log 20.0 .. EQ_MAX_FREQ, [eq.bands[3].freq];
    Eq4Gain "EQ 4 gain" Linear -18.0 .. EQ_MAX_GAIN, [eq.bands[3].gain];
    Eq4Q "EQ 4 width" Log 0.3 .. EQ_MAX_Q, [eq.bands[3].q];
    Eq5Freq "EQ 5 frequency" Log 20.0 .. EQ_MAX_FREQ, [eq.bands[4].freq];
    Eq5Gain "EQ 5 gain" Linear -18.0 .. EQ_MAX_GAIN, [eq.bands[4].gain];
    Eq5Q "EQ 5 width" Log 0.3 .. EQ_MAX_Q, [eq.bands[4].q];
    FilterOn "filter on/off" Switch 0.0 .. 1.0, [filter.on];
    FilterCutoff "filter cutoff" Log 20.0 .. 20_000.0, [filter.cutoff];
    FilterResonance "filter resonance" Linear 0.0 .. 1.0, [filter.resonance];
    CrushOn "bitcrusher on/off" Switch 0.0 .. 1.0, [crush.on];
    CrushBits "bitcrusher bits" Linear 1.0 .. CRUSH_MAX_BITS, [crush.bits];
    CrushRate "bitcrusher rate" Log 200.0 .. CRUSH_MAX_RATE, [crush.rate];
    CrushMix "bitcrusher mix" Linear 0.0 .. 1.0, [crush.mix];
    SaturateOn "saturator on/off" Switch 0.0 .. 1.0, [saturate.on];
    SaturateDrive "saturator drive" Linear 0.0 .. SATURATE_MAX_DRIVE_DB, [saturate.drive_db];
    SaturateLevel "saturator level" Linear -24.0 .. SATURATE_MAX_LEVEL_DB, [saturate.level_db];
    SaturateMix "saturator mix" Linear 0.0 .. 1.0, [saturate.mix];
    OttOn "OTT on/off" Switch 0.0 .. 1.0, [ott.on];
    OttDepth "OTT depth" Linear 0.0 .. 1.0, [ott.depth];
    OttTime "OTT time" Log 0.1 .. OTT_MAX_TIME, [ott.time];
    OttLow "OTT low" Linear -12.0 .. OTT_MAX_GAIN_DB, [ott.low_db];
    OttMid "OTT mid" Linear -12.0 .. OTT_MAX_GAIN_DB, [ott.mid_db];
    OttHigh "OTT high" Linear -12.0 .. OTT_MAX_GAIN_DB, [ott.high_db];
    DelayOn "delay on/off" Switch 0.0 .. 1.0, [delay.on];
    DelayTime "delay time" Linear 1.0 .. 16.0, [delay.steps];
    DelayFeedback "delay feedback" Linear 0.0 .. 0.9, [delay.feedback];
    DelayMix "delay mix" Linear 0.0 .. 1.0, [delay.mix];
    ReverbOn "reverb on/off" Switch 0.0 .. 1.0, [reverb.on];
    ReverbSize "reverb size" Linear 0.0 .. 1.0, [reverb.size];
    ReverbDamp "reverb damping" Linear 0.0 .. 1.0, [reverb.damp];
    ReverbMix "reverb mix" Linear 0.0 .. 1.0, [reverb.mix];
    DuckOn "ducker on/off" Switch 0.0 .. 1.0, [duck.on];
    DuckDepth "ducker depth" Linear 0.0 .. 1.0, [duck.depth];
    DuckRelease "ducker release" Log 0.02 .. DUCK_MAX_RELEASE, [duck.release];
    DuckShape "ducker shape" Linear 0.0 .. 1.0, [duck.shape];
    LimiterOn "limiter on/off" Switch 0.0 .. 1.0, [limiter.on];
    LimiterGain "limiter gain" Linear 0.0 .. LIMITER_MAX_GAIN_DB, [limiter.gain_db];
    LimiterCeiling "limiter ceiling" Linear -12.0 .. 0.0, [limiter.ceiling_db];
    LimiterRelease "limiter release" Log 0.01 .. LIMITER_MAX_RELEASE, [limiter.release];
}}

impl FxParam {
    /// An EQ band's frequency, gain and width.
    pub fn eq_band(band: usize) -> [FxParam; 3] {
        use FxParam::*;
        [
            [Eq1Freq, Eq1Gain, Eq1Q],
            [Eq2Freq, Eq2Gain, Eq2Q],
            [Eq3Freq, Eq3Gain, Eq3Q],
            [Eq4Freq, Eq4Gain, Eq4Q],
            [Eq5Freq, Eq5Gain, Eq5Q],
        ][band % EQ_BANDS]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    /// Moves every control over its travel: it must land where it was put,
    /// inside what `Project::sanitize` allows.
    macro_rules! check {
        ($params:ident, $owner:expr, $wrap:expr) => {
            for &param in $params::ALL {
                for at in [0.0, 0.3, 1.0] {
                    let mut owner = $owner;
                    param.set_position(&mut owner, at);
                    let landed = param.position(&owner);
                    // Whole numbers land on the nearest one.
                    let slack = if param.is_switch() { 0.31 } else { 0.09 };
                    assert!((landed - at).abs() < slack, "{param:?}: {at} gave {landed}");
                    let mut project = Project::new();
                    $wrap(&mut project, owner.clone());
                    let before = project.clone();
                    project.sanitize();
                    assert!(project == before, "{param:?} at {at} is out of range");
                }
            }
        };
    }

    fn add(project: &mut Project, instrument: Instrument) {
        let mut channel = Channel::synth("X");
        channel.instrument = instrument;
        project.add_channel(channel);
    }

    #[test]
    fn every_control_moves_its_setting_and_stays_in_range() {
        check!(SynthParam, SynthParams::default(), |p: &mut Project, s| {
            add(p, Instrument::Synth(s))
        });
        check!(BassParam, BassParams::default(), |p: &mut Project, s| add(
            p,
            Instrument::Bass(s)
        ));
        check!(
            SamplerParam,
            SamplerParams::default(),
            |p: &mut Project, s| add(p, Instrument::Sampler(s))
        );
        check!(FxParam, TrackFx::default(), |p: &mut Project, fx| p.mixer
            [1]
        .fx = fx);
    }

    #[test]
    fn every_control_has_a_name_of_its_own() {
        for labels in [
            SynthParam::ALL
                .iter()
                .map(|p| p.label())
                .collect::<Vec<_>>(),
            BassParam::ALL.iter().map(|p| p.label()).collect(),
            SamplerParam::ALL.iter().map(|p| p.label()).collect(),
            FxParam::ALL.iter().map(|p| p.label()).collect(),
        ] {
            let unique: std::collections::HashSet<_> = labels.iter().collect();
            assert_eq!(unique.len(), labels.len());
        }
    }
}

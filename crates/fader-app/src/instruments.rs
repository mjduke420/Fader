//! The Channel panel's controls for Fader's own instruments: the sampler, the
//! synth and the bass synth. Right-click any of them to automate it.

use crate::widgets::{automate_menu, automated, slider};
use crate::{theme, widgets};
use eframe::egui::{self, vec2, DragValue, RichText, Slider};
use fader_core::arp::{ARP_MAX_OCTAVES, ARP_MIN_GATE, ARP_RATES};
use fader_core::audio_clip::FOLLOW_BPM_RANGE;
use fader_core::presets::{bass_presets, synth_presets};
use fader_core::{
    Arp, ArpMode, AutoTarget, BassParam, BassParams, FilterKind, Lfo, LfoShape, LfoTarget, Mods,
    SamplerParam, SamplerParams, SynthParam, SynthParams, Unison, Wave, BASS_MAX_DETUNE,
    BASS_MAX_ENV_OCTAVES, BASS_MAX_GLIDE, CUT_GROUPS, LFO_DIVISIONS, LFO_MAX_HZ, LFO_MIN_HZ,
    MAX_UNISON, PITCH_ENV_MAX, PITCH_ENV_MAX_TIME, PITCH_ENV_MIN_TIME, SAMPLER_MAX_ATTACK,
    SAMPLER_MAX_DECAY, SAMPLER_MAX_GLIDE, SAMPLER_MAX_RELEASE, SAMPLER_MAX_TUNE, UNISON_MAX_DETUNE,
};

/// What a click in the panel asks for.
type Wanted = Option<AutoTarget>;

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.separator();
    ui.label(RichText::new(text).color(theme::TEXT_DIM).small());
}

fn choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut T,
    all: &[T],
    label: fn(T) -> &'static str,
) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(label(*value))
        .width(84.0)
        .show_ui(ui, |ui| {
            for &option in all {
                crate::widgets::pick_value(ui, value, option, label(option));
            }
        });
}

/// The arpeggiator, which any instrument can have.
pub fn arp(ui: &mut egui::Ui, arp: &mut Arp) {
    ui.checkbox(&mut arp.on, "Arpeggiator").on_hover_text(
        "Plays the notes of a chord one after another, in patterns and from the keys. \
         The chords stay as written in the piano roll",
    );
    if !arp.on {
        return;
    }
    ui.horizontal(|ui| {
        choice(ui, "arp_mode", &mut arp.mode, &ArpMode::ALL, ArpMode::label);
        let speed = ARP_RATES.iter().find(|(ticks, _)| *ticks == arp.rate);
        egui::ComboBox::from_id_salt("arp_rate")
            .selected_text(speed.map_or("1/16", |(_, label)| label))
            .width(60.0)
            .show_ui(ui, |ui| {
                for (ticks, label) in ARP_RATES {
                    crate::widgets::pick_value(ui, &mut arp.rate, ticks, label);
                }
            });
    });
    ui.add(Slider::new(&mut arp.octaves, 1..=ARP_MAX_OCTAVES).text("Octaves"));
    ui.add(slider(ui, &mut arp.gate, ARP_MIN_GATE..=1.0).text("Gate"))
        .on_hover_text("How much of its time each note sounds: low is choppy, 1 runs together");
}

fn seconds<'a>(ui: &egui::Ui, value: &'a mut f32, max: f32, label: &str) -> Slider<'a> {
    slider(ui, value, 0.001..=max)
        .logarithmic(true)
        .suffix(" s")
        .text(label)
}

/// Ready-made sounds; picking one replaces the settings.
fn preset_picker<T: Clone + PartialEq>(
    ui: &mut egui::Ui,
    params: &mut T,
    presets: Vec<(&'static str, T)>,
) {
    let current = presets
        .iter()
        .find(|(_, preset)| preset == params)
        .map_or("Your own", |(name, _)| name);
    ui.horizontal(|ui| {
        ui.label("Sound");
        egui::ComboBox::from_id_salt("preset")
            .selected_text(current)
            .width(110.0)
            .show_ui(ui, |ui| {
                for (name, preset) in &presets {
                    if crate::widgets::pick(ui, *name == current, *name).clicked() {
                        *params = preset.clone();
                    }
                }
            })
            .response
            .on_hover_text(
                "Ready-made sounds. Picking one replaces these settings; undo brings them back",
            );
    });
}

/// The automation targets of the moving parts, which each instrument has
/// under its own name.
struct MotionTargets {
    /// Depth, synced speed and free rate of each LFO.
    lfos: [[AutoTarget; 3]; 2],
    /// Amount and time of the pitch envelope.
    pitch: [AutoTarget; 2],
}

macro_rules! motion_targets {
    ($target:ident, $param:ident, $channel:expr) => {
        MotionTargets {
            lfos: [
                [
                    AutoTarget::$target($channel, $param::Lfo1Depth),
                    AutoTarget::$target($channel, $param::Lfo1Division),
                    AutoTarget::$target($channel, $param::Lfo1Hz),
                ],
                [
                    AutoTarget::$target($channel, $param::Lfo2Depth),
                    AutoTarget::$target($channel, $param::Lfo2Division),
                    AutoTarget::$target($channel, $param::Lfo2Hz),
                ],
            ],
            pitch: [
                AutoTarget::$target($channel, $param::PitchAmount),
                AutoTarget::$target($channel, $param::PitchTime),
            ],
        }
    };
}

/// The pitch envelope and both LFOs. A sampler has no `filter` for them to
/// move.
fn motion(
    ui: &mut egui::Ui,
    mods: &mut Mods,
    filter: bool,
    targets: &MotionTargets,
    wanted: &mut Wanted,
) {
    heading(ui, "PITCH ENVELOPE");
    let env = &mut mods.pitch_env;
    let amount = slider(ui, &mut env.amount, -PITCH_ENV_MAX..=PITCH_ENV_MAX)
        .step_by(0.1)
        .suffix(" st")
        .text("Start");
    automated(ui, amount, targets.pitch[0], wanted).on_hover_text(
        "Each note starts this far from its pitch and falls onto it: 24 st gives an 808 its punch",
    );
    let time = slider(ui, &mut env.time, PITCH_ENV_MIN_TIME..=PITCH_ENV_MAX_TIME)
        .logarithmic(true)
        .suffix(" s")
        .text("Time");
    automated(ui, time, targets.pitch[1], wanted);
    for (index, lfo) in [&mut mods.lfo1, &mut mods.lfo2].into_iter().enumerate() {
        ui.push_id(("lfo", index), |ui| {
            heading(ui, &format!("LFO {}", index + 1));
            lfo_controls(ui, lfo, filter, &targets.lfos[index], wanted);
        });
    }
}

fn lfo_controls(
    ui: &mut egui::Ui,
    lfo: &mut Lfo,
    filter: bool,
    [depth, division, hz]: &[AutoTarget; 3],
    wanted: &mut Wanted,
) {
    ui.horizontal(|ui| {
        ui.label("Moves");
        let targets = if filter {
            &LfoTarget::ALL[..]
        } else {
            &LfoTarget::ALL[1..]
        };
        if !targets.contains(&lfo.target) {
            // Nothing for it to do here, so show it as what it can be.
            lfo.target = targets[0];
        }
        choice(ui, "lfo-target", &mut lfo.target, targets, LfoTarget::label);
        choice(
            ui,
            "lfo-shape",
            &mut lfo.shape,
            &LfoShape::ALL,
            LfoShape::label,
        );
        shape_preview(ui, lfo.shape);
    });
    automated(
        ui,
        slider(ui, &mut lfo.depth, 0.0..=1.0).text("Depth"),
        *depth,
        wanted,
    )
    .on_hover_text("How far it moves it; 0 is off");
    ui.horizontal(|ui| {
        ui.checkbox(&mut lfo.sync, "In time")
            .on_hover_text("Runs in time with the song. Untick to set it in cycles a second");
        if lfo.sync {
            let last = LFO_DIVISIONS.len() as u8 - 1;
            let speed = slider(ui, &mut lfo.division, 0..=last)
                .custom_formatter(|v, _| {
                    LFO_DIVISIONS
                        .get(v as usize)
                        .map_or("", |(name, _)| name)
                        .to_string()
                })
                .custom_parser(|text| {
                    let name = text.trim();
                    let at = LFO_DIVISIONS.iter().position(|(n, _)| *n == name)?;
                    Some(at as f64)
                });
            automated(ui, speed, *division, wanted)
                .on_hover_text("How long one cycle takes. Automate it for a changing wobble");
        } else {
            let rate = slider(ui, &mut lfo.hz, LFO_MIN_HZ..=LFO_MAX_HZ)
                .logarithmic(true)
                .suffix(" Hz");
            automated(ui, rate, *hz, wanted);
        }
    });
}

/// Two cycles of an LFO's shape.
fn shape_preview(ui: &mut egui::Ui, shape: LfoShape) {
    /// Stand-in levels to draw the random shape with.
    const RANDOM: [f32; 4] = [0.4, -0.7, 0.9, -0.2];
    let (rect, _) = ui.allocate_exact_size(vec2(44.0, 18.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, theme::WELL);
    let cycles = if shape == LfoShape::Random { 4.0 } else { 2.0 };
    let points: Vec<egui::Pos2> = (0..rect.width() as usize)
        .map(|x| {
            let at = x as f32 / rect.width() * cycles;
            let level = shape.level(at.fract(), RANDOM[at as usize % RANDOM.len()]);
            egui::pos2(
                rect.left() + x as f32,
                rect.center().y - level * (rect.height() / 2.0 - 2.0),
            )
        })
        .collect();
    painter.add(egui::Shape::line(points, theme::stroke(1.0, theme::ACCENT)));
}

fn unison_controls(
    ui: &mut egui::Ui,
    unison: &mut Unison,
    [voices, detune, spread]: [AutoTarget; 3],
    wanted: &mut Wanted,
) {
    heading(ui, "UNISON");
    let count = slider(ui, &mut unison.voices, 1..=MAX_UNISON).text("Voices");
    automated(ui, count, voices, wanted)
        .on_hover_text("Detuned copies of the oscillators, for a big, wide sound; 1 is off");
    ui.add_enabled_ui(unison.voices > 1, |ui| {
        let cents = slider(ui, &mut unison.detune, 0.0..=UNISON_MAX_DETUNE)
            .suffix(" ct")
            .text("Detune");
        automated(ui, cents, detune, wanted);
        let width = slider(ui, &mut unison.spread, 0.0..=1.0).text("Width");
        automated(ui, width, spread, wanted);
    });
}

/// Returns true when the user asked to browse for a sample.
pub fn sampler(
    ui: &mut egui::Ui,
    params: &mut SamplerParams,
    channel: usize,
    bpm: f32,
    wanted: &mut Wanted,
) -> bool {
    let file = params
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "(no sample)".to_string());
    let mut browse = false;
    ui.horizontal(|ui| {
        ui.label("Sample");
        ui.label(RichText::new(file).color(theme::ACCENT));
        browse = ui.button("Browse…").clicked();
    });
    ui.horizontal(|ui| {
        ui.label("Root note");
        ui.add(DragValue::new(&mut params.root).range(0..=127));
        ui.label(RichText::new(widgets::note_name(params.root)).color(theme::TEXT_DIM));
    });
    ui.checkbox(
        &mut params.one_shot,
        "One-shot (play to the end, ignore note length)",
    );
    if !params.slices.is_empty() {
        let first = widgets::note_name(params.root);
        ui.label(format!(
            "{} slices, one a key from {first} up",
            params.slices.len()
        ));
    }
    let mut follows = params.follow_bpm > 0.0;
    ui.horizontal(|ui| {
        if ui
            .checkbox(&mut follows, "Follow tempo")
            .on_hover_text("Stretches it to the song's tempo without changing its pitch")
            .changed()
        {
            params.follow_bpm = if follows { bpm } else { 0.0 };
        }
        if follows {
            let value = DragValue::new(&mut params.follow_bpm)
                .range(FOLLOW_BPM_RANGE.0..=FOLLOW_BPM_RANGE.1)
                .speed(0.1)
                .max_decimals(2)
                .prefix("made at ")
                .suffix(" bpm");
            ui.add(value);
        }
    });
    sampler_shape(ui, params, channel, wanted);
    let targets = motion_targets!(Sampler, SamplerParam, channel);
    motion(ui, &mut params.mods, false, &targets, wanted);
    ui.separator();
    ui.label(
        RichText::new("Double-click a sample in the browser to add it as a new channel.")
            .color(theme::TEXT_DIM)
            .small(),
    );
    browse
}

/// Tuning, where it starts, its envelope, cut group and mono glide.
fn sampler_shape(ui: &mut egui::Ui, p: &mut SamplerParams, channel: usize, wanted: &mut Wanted) {
    let target = |param| AutoTarget::Sampler(channel, param);
    heading(ui, "PITCH & START");
    let tune = slider(ui, &mut p.tune, -SAMPLER_MAX_TUNE..=SAMPLER_MAX_TUNE)
        .step_by(0.01)
        .suffix(" st")
        .text("Tune");
    automated(ui, tune, target(SamplerParam::Tune), wanted)
        .on_hover_text("Semitones up or down; double-click to type, e.g. to put an 808 in key");
    let start = slider(ui, &mut p.start, 0.0..=0.99).text("Start");
    automated(ui, start, target(SamplerParam::Start), wanted).on_hover_text("Skip into the sample");
    let reverse = ui.checkbox(&mut p.reverse, "Reverse");
    automate_menu(&reverse, target(SamplerParam::Reverse), wanted);
    heading(ui, "ENVELOPE");
    let attack = slider(ui, &mut p.attack, 0.0..=SAMPLER_MAX_ATTACK)
        .logarithmic(true)
        .suffix(" s")
        .text("Attack");
    automated(ui, attack, target(SamplerParam::Attack), wanted);
    let decay = slider(ui, &mut p.decay, 0.0..=SAMPLER_MAX_DECAY)
        .logarithmic(true)
        .suffix(" s")
        .text("Decay");
    automated(ui, decay, target(SamplerParam::Decay), wanted).on_hover_text(
        "Fades the sound out over this time; 0 plays it whole. Shortens long 808s and crashes",
    );
    ui.add_enabled_ui(!p.one_shot, |ui| {
        let release = seconds(ui, &mut p.release, SAMPLER_MAX_RELEASE, "Release");
        automated(ui, release, target(SamplerParam::Release), wanted);
    });
    heading(ui, "CUT & GLIDE");
    ui.horizontal(|ui| {
        ui.label("Cut group");
        let label = |g: u8| {
            if g == 0 {
                "None".to_string()
            } else {
                g.to_string()
            }
        };
        egui::ComboBox::from_id_salt("sampler-cut")
            .selected_text(label(p.cut))
            .width(60.0)
            .show_ui(ui, |ui| {
                for group in 0..=CUT_GROUPS {
                    crate::widgets::pick_value(ui, &mut p.cut, group, label(group));
                }
            });
    })
    .response
    .on_hover_text(
        "Channels in the same group stop each other: put the open and closed hats in one",
    );
    ui.checkbox(&mut p.mono, "Mono (each note stops the one before)");
    ui.add_enabled_ui(p.mono, |ui| {
        let glide = slider(ui, &mut p.glide, 0.0..=SAMPLER_MAX_GLIDE)
            .suffix(" s")
            .text("Glide");
        automated(ui, glide, target(SamplerParam::Glide), wanted)
            .on_hover_text("Overlap two notes to slide between them, as an 808 does");
    });
}

/// The bass synth: mono, with glide between overlapping notes.
pub fn bass(ui: &mut egui::Ui, p: &mut BassParams, channel: usize, wanted: &mut Wanted) {
    let target = |param| AutoTarget::Bass(channel, param);
    preset_picker(ui, p, bass_presets());
    ui.horizontal(|ui| {
        ui.label("Wave");
        choice(ui, "bass-wave", &mut p.wave, &Wave::ALL, Wave::label);
        let sub = widgets::knob(ui, &mut p.sub, 0.0..=1.0, 0.6, "Sub");
        automate_menu(&sub, target(BassParam::Sub), wanted);
        let reese = widgets::knob(ui, &mut p.reese, 0.0..=1.0, 0.0, "Reese");
        automate_menu(&reese, target(BassParam::Reese), wanted);
    });
    let detune = slider(ui, &mut p.detune, 0.0..=BASS_MAX_DETUNE)
        .suffix(" ct")
        .text("Reese detune");
    automated(ui, detune, target(BassParam::Detune), wanted);
    heading(ui, "FILTER");
    choice(
        ui,
        "filter",
        &mut p.filter,
        &FilterKind::ALL,
        FilterKind::label,
    );
    let cutoff = slider(ui, &mut p.cutoff, 20.0..=8_000.0)
        .logarithmic(true)
        .suffix(" Hz")
        .text("Cutoff");
    automated(ui, cutoff, target(BassParam::Cutoff), wanted);
    let resonance = slider(ui, &mut p.resonance, 0.0..=1.0).text("Resonance");
    automated(ui, resonance, target(BassParam::Resonance), wanted);
    let amount = slider(ui, &mut p.env_amount, 0.0..=BASS_MAX_ENV_OCTAVES)
        .suffix(" oct")
        .text("Env amount");
    automated(ui, amount, target(BassParam::EnvAmount), wanted);
    let decay = seconds(ui, &mut p.env_decay, 5.0, "Env decay");
    automated(ui, decay, target(BassParam::EnvDecay), wanted);
    let drive = slider(ui, &mut p.drive, 0.0..=1.0).text("Drive");
    automated(ui, drive, target(BassParam::Drive), wanted);
    heading(ui, "AMP & GLIDE");
    let attack = seconds(ui, &mut p.attack, 5.0, "Attack");
    automated(ui, attack, target(BassParam::Attack), wanted);
    let decay = seconds(ui, &mut p.decay, 5.0, "Decay");
    automated(ui, decay, target(BassParam::Decay), wanted);
    let sustain = slider(ui, &mut p.sustain, 0.0..=1.0).text("Sustain");
    automated(ui, sustain, target(BassParam::Sustain), wanted);
    let release = seconds(ui, &mut p.release, 5.0, "Release");
    automated(ui, release, target(BassParam::Release), wanted);
    let glide = slider(ui, &mut p.glide, 0.0..=BASS_MAX_GLIDE)
        .suffix(" s")
        .text("Glide");
    automated(ui, glide, target(BassParam::Glide), wanted)
        .on_hover_text("Overlap two notes to glide between them");
    let unison = [
        target(BassParam::UnisonVoices),
        target(BassParam::UnisonDetune),
        target(BassParam::UnisonSpread),
    ];
    unison_controls(ui, &mut p.unison, unison, wanted);
    let targets = motion_targets!(Bass, BassParam, channel);
    motion(ui, &mut p.mods, true, &targets, wanted);
}

/// Level, semitones and cents of each oscillator.
const OSC_TARGETS: [[SynthParam; 3]; 3] = [
    [
        SynthParam::Osc1Level,
        SynthParam::Osc1Coarse,
        SynthParam::Osc1Fine,
    ],
    [
        SynthParam::Osc2Level,
        SynthParam::Osc2Coarse,
        SynthParam::Osc2Fine,
    ],
    [
        SynthParam::Osc3Level,
        SynthParam::Osc3Coarse,
        SynthParam::Osc3Fine,
    ],
];

pub fn synth(ui: &mut egui::Ui, p: &mut SynthParams, channel: usize, wanted: &mut Wanted) {
    let target = |param| AutoTarget::Synth(channel, param);
    preset_picker(ui, p, synth_presets());
    for (index, osc) in p.osc.iter_mut().enumerate() {
        let [level, coarse, fine] = OSC_TARGETS[index].map(target);
        ui.push_id(("osc", index), |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("Osc {}", index + 1));
                choice(ui, "wave", &mut osc.wave, &Wave::ALL, Wave::label);
                let semitones = DragValue::new(&mut osc.coarse)
                    .range(-48..=48)
                    .suffix(" st");
                let semitones = ui.add(semitones).on_hover_text("Semitones");
                automate_menu(&semitones, coarse, wanted);
                let cents = DragValue::new(&mut osc.fine)
                    .range(-100.0..=100.0)
                    .suffix(" ct");
                let cents = ui.add(cents).on_hover_text("Cents");
                automate_menu(&cents, fine, wanted);
                let knob = widgets::knob(ui, &mut osc.level, 0.0..=1.0, 0.5, "Level");
                automate_menu(&knob, level, wanted);
            });
        });
    }
    heading(ui, "ENVELOPE");
    let attack = seconds(ui, &mut p.attack, 5.0, "Attack");
    automated(ui, attack, target(SynthParam::Attack), wanted);
    let decay = seconds(ui, &mut p.decay, 5.0, "Decay");
    automated(ui, decay, target(SynthParam::Decay), wanted);
    let sustain = slider(ui, &mut p.sustain, 0.0..=1.0).text("Sustain");
    automated(ui, sustain, target(SynthParam::Sustain), wanted);
    let release = seconds(ui, &mut p.release, 5.0, "Release");
    automated(ui, release, target(SynthParam::Release), wanted);
    heading(ui, "FILTER");
    choice(
        ui,
        "filter",
        &mut p.filter,
        &FilterKind::ALL,
        FilterKind::label,
    );
    let cutoff = slider(ui, &mut p.cutoff, 40.0..=18_000.0)
        .logarithmic(true)
        .suffix(" Hz")
        .text("Cutoff");
    automated(ui, cutoff, AutoTarget::SynthCutoff(channel), wanted);
    let resonance = slider(ui, &mut p.resonance, 0.0..=1.0).text("Resonance");
    automated(ui, resonance, AutoTarget::SynthResonance(channel), wanted);
    let unison = [
        target(SynthParam::UnisonVoices),
        target(SynthParam::UnisonDetune),
        target(SynthParam::UnisonSpread),
    ];
    unison_controls(ui, &mut p.unison, unison, wanted);
    let targets = motion_targets!(Synth, SynthParam, channel);
    motion(ui, &mut p.mods, true, &targets, wanted);
}

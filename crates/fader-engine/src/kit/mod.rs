//! Fader's own sounds: a drum kit and pitched instruments synthesised from
//! scratch, written into the sample library as ordinary WAV files so the
//! browser, sampler, pads and projects treat them like any other sample.

mod drums;
mod dsp;
mod effects;
mod ensemble;
mod tonal;

use crate::sample::write_wav;
use std::path::{Path, PathBuf};

/// The folder in the sample library that holds the kit.
pub const KIT_FOLDER: &str = "Fader Kit";
pub const DRUMS_FOLDER: &str = "Drums";
pub const INSTRUMENTS_FOLDER: &str = "Instruments";
pub const EFFECTS_FOLDER: &str = "Effects";

/// One sound in the kit.
pub struct KitSound {
    /// `DRUMS_FOLDER`, `INSTRUMENTS_FOLDER` or `EFFECTS_FOLDER`.
    pub folder: &'static str,
    /// The file name without `.wav`.
    pub name: &'static str,
    /// The MIDI note a pitched instrument was rendered at; drums have none
    /// and play as one-shots.
    pub root: Option<u8>,
    /// The tempo a riser fills whole bars at, so it can follow the song's.
    pub bpm: Option<f32>,
    render: fn() -> Vec<f32>,
}

impl KitSound {
    /// The sound as interleaved stereo at `RATE`.
    pub fn render(&self) -> Vec<f32> {
        (self.render)()
    }

    pub fn file_name(&self) -> String {
        format!("{}.wav", self.name)
    }

    /// Where the sound lives in a sample library folder.
    pub fn path_in(&self, library: &Path) -> PathBuf {
        library
            .join(KIT_FOLDER)
            .join(self.folder)
            .join(self.file_name())
    }
}

const fn drum(name: &'static str, render: fn() -> Vec<f32>) -> KitSound {
    KitSound {
        folder: DRUMS_FOLDER,
        name,
        root: None,
        bpm: None,
        render,
    }
}

const fn effect(name: &'static str, bpm: Option<f32>, render: fn() -> Vec<f32>) -> KitSound {
    KitSound {
        folder: EFFECTS_FOLDER,
        name,
        root: None,
        bpm,
        render,
    }
}

const fn instrument(name: &'static str, root: u8, render: fn() -> Vec<f32>) -> KitSound {
    KitSound {
        folder: INSTRUMENTS_FOLDER,
        name,
        root: Some(root),
        bpm: None,
        render,
    }
}

/// The sample rate kit sounds are rendered and written at.
pub const RATE: u32 = dsp::RATE as u32;

static SOUNDS: [KitSound; 32] = [
    drum("Kick", drums::kick),
    drum("Boom", drums::boom),
    drum("Snare", drums::snare),
    drum("Clap", drums::clap),
    drum("Closed Hat", drums::closed_hat),
    drum("Open Hat", drums::open_hat),
    drum("Ride", drums::ride),
    drum("Crash", drums::crash),
    drum("Rim", drums::rim),
    drum("Low Tom", drums::low_tom),
    drum("High Tom", drums::high_tom),
    drum("Cowbell", drums::cowbell),
    drum("Shaker", drums::shaker),
    drum("Punch Kick", drums::punch_kick),
    drum("Break Snare", drums::break_snare),
    drum("Trap Snare", drums::trap_snare),
    instrument("Bass Pluck", tonal::BASS_ROOT, tonal::bass_pluck),
    instrument("Sub Bass", tonal::BASS_ROOT, tonal::sub_bass),
    instrument("Electric Piano", tonal::KEYS_ROOT, tonal::electric_piano),
    instrument("Pluck", tonal::KEYS_ROOT, tonal::pluck),
    instrument("Saw Lead", tonal::KEYS_ROOT, tonal::saw_lead),
    instrument("Warm Pad", tonal::KEYS_ROOT, tonal::warm_pad),
    instrument("Organ", tonal::KEYS_ROOT, tonal::organ),
    instrument("Bell", tonal::BELL_ROOT, tonal::bell),
    instrument("Choir", tonal::KEYS_ROOT, ensemble::choir),
    instrument("Horns", tonal::KEYS_ROOT, ensemble::horns),
    instrument("80s Bass", tonal::BASS_ROOT, ensemble::eighties_bass),
    effect("Riser", Some(effects::TEMPO), effects::riser),
    effect("Synth Riser", Some(effects::TEMPO), effects::synth_riser),
    effect("Downlifter", Some(effects::TEMPO), effects::downlifter),
    effect("Impact", None, effects::impact),
    effect("Sub Drop", None, effects::sub_drop),
];

/// Every sound in the kit.
pub fn sounds() -> impl Iterator<Item = &'static KitSound> {
    SOUNDS.iter()
}

/// Finds a kit sound by its name, such as "Kick".
pub fn sound(name: &str) -> Option<&'static KitSound> {
    sounds().find(|s| s.name == name)
}

/// Writes any kit sound missing from `library` and returns how many it
/// wrote. Existing files are left alone, so a user's edits survive.
pub fn install(library: &Path) -> Result<usize, String> {
    let mut written = 0;
    for sound in sounds() {
        let path = sound.path_in(library);
        if path.exists() {
            continue;
        }
        let dir = path.parent().ok_or("kit path has no folder")?;
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        // Write beside the target and rename, so an interrupted run never
        // leaves a half-written file that looks finished.
        let partial = path.with_extension("wav.part");
        write_wav(&partial, &sound.render(), RATE)?;
        std::fs::rename(&partial, &path)
            .map_err(|e| format!("could not finish {}: {e}", path.display()))?;
        written += 1;
    }
    Ok(written)
}

/// The root note of a pitched kit instrument at `path`, or `None` for drums
/// and any file that is not part of the kit.
pub fn instrument_root(path: &Path) -> Option<u8> {
    in_kit(path)?.root
}

/// The tempo a kit riser at `path` was made at, for one that should follow
/// the song's.
pub fn effect_bpm(path: &Path) -> Option<f32> {
    in_kit(path)?.bpm
}

/// The kit sound a file is, going by its folders and name.
fn in_kit(path: &Path) -> Option<&'static KitSound> {
    let folder = path.parent()?;
    let sound = sound(path.file_stem()?.to_str()?)?;
    let here = folder.file_name()? == sound.folder && folder.parent()?.file_name()? == KIT_FOLDER;
    here.then_some(sound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;
    use dsp::frames;

    fn left(stereo: &[f32]) -> Vec<f32> {
        stereo.iter().step_by(2).copied().collect()
    }

    /// Zero crossings per second: a rough measure of how bright or high a
    /// sound is.
    fn crossings_per_second(samples: &[f32]) -> f32 {
        let crossings = samples
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        crossings as f32 / (samples.len() as f32 / dsp::RATE)
    }

    #[test]
    fn every_sound_is_audible_finite_and_within_range() {
        for sound in sounds() {
            let audio = sound.render();
            assert!(!audio.is_empty(), "{} is empty", sound.name);
            assert_eq!(audio.len() % 2, 0, "{} is not stereo", sound.name);
            assert!(
                audio.iter().all(|s| s.is_finite() && s.abs() <= 1.0),
                "{} clips or is not finite",
                sound.name
            );
            let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(peak > 0.5, "{} is too quiet: {peak}", sound.name);
            assert!(
                audio.len() / 2 < 6 * RATE as usize,
                "{} is too long",
                sound.name
            );
        }
    }

    #[test]
    fn sounds_end_in_silence_so_they_never_click() {
        for sound in sounds() {
            let audio = sound.render();
            let last = audio[audio.len() - 2..]
                .iter()
                .fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(last < 1e-3, "{} ends at {last}", sound.name);
        }
    }

    #[test]
    fn rendering_is_repeatable() {
        let snare = sound("Snare").expect("snare");
        assert_eq!(snare.render(), snare.render());
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<&str> = sounds().map(|s| s.name).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn a_kick_is_much_lower_than_a_hat() {
        let kick = crossings_per_second(&left(&sound("Kick").expect("kick").render()));
        let hat = crossings_per_second(&left(&sound("Closed Hat").expect("hat").render()));
        assert!(kick < 300.0, "kick {kick}");
        assert!(hat > 3_000.0, "hat {hat}");
    }

    /// The pitch of a harmonic sound by autocorrelation: the shortest lag
    /// at which the sound nearly repeats itself.
    fn pitch(samples: &[f32]) -> f32 {
        let window = &samples[frames(0.05)..frames(0.05) + 4_096];
        let corr = |lag: usize| -> f32 {
            window[..window.len() - lag]
                .iter()
                .zip(&window[lag..])
                .map(|(a, b)| a * b)
                .sum()
        };
        // Skip the lags that only match because they are short: start after
        // the correlation first goes negative. Search down to 30 Hz.
        let first_dip = (1..1_600).find(|&l| corr(l) < 0.0).expect("a dip");
        let lags = first_dip..1_600;
        let best = lags.clone().map(corr).fold(f32::MIN, f32::max);
        let lag = lags
            .clone()
            .find(|&l| corr(l) >= best * 0.9 && corr(l) >= corr(l - 1) && corr(l) >= corr(l + 1))
            .expect("a period");
        dsp::RATE / lag as f32
    }

    #[test]
    fn pitched_instruments_sound_at_their_root_note() {
        for name in [
            "Bass Pluck",
            "Sub Bass",
            "Electric Piano",
            "Pluck",
            "Saw Lead",
            "Choir",
            "Horns",
            "80s Bass",
        ] {
            let kit_sound = sound(name).expect(name);
            let measured = pitch(&left(&kit_sound.render()));
            let expected = dsp::note_freq(kit_sound.root.expect("pitched"));
            assert!(
                (measured / expected - 1.0).abs() < 0.03,
                "{name}: {measured} Hz, expected {expected}"
            );
        }
    }

    fn temp_library(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fader-kit-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn install_writes_every_sound_once_and_they_load_back() {
        let library = temp_library("install");
        let count = sounds().count();
        assert_eq!(install(&library), Ok(count));
        assert_eq!(install(&library), Ok(0), "second install rewrote files");
        let kick = sound("Kick").expect("kick");
        let loaded = Sample::load(&kick.path_in(&library)).expect("kick loads");
        assert_eq!(loaded.frames(), kick.render().len() / 2);
        let leftovers = std::fs::read_dir(library.join(KIT_FOLDER).join(DRUMS_FOLDER))
            .expect("drums folder")
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "part"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = std::fs::remove_dir_all(&library);
    }

    #[test]
    fn install_keeps_a_file_the_user_replaced() {
        let library = temp_library("keep");
        let snare = sound("Snare").expect("snare").path_in(&library);
        std::fs::create_dir_all(snare.parent().expect("folder")).expect("mkdir");
        std::fs::write(&snare, b"mine").expect("write");
        install(&library).expect("install");
        assert_eq!(std::fs::read(&snare).expect("read"), b"mine");
        let _ = std::fs::remove_dir_all(&library);
    }

    #[test]
    fn instrument_root_knows_kit_instruments_only() {
        let lib = Path::new("/lib");
        let bass = sound("Bass Pluck").expect("bass").path_in(lib);
        let kick = sound("Kick").expect("kick").path_in(lib);
        assert_eq!(instrument_root(&bass), Some(tonal::BASS_ROOT));
        assert_eq!(instrument_root(&kick), None);
        assert_eq!(
            instrument_root(Path::new("/elsewhere/Instruments/Bass Pluck.wav")),
            None
        );
    }
}

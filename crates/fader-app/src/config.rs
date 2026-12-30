//! Settings kept between runs: sample library folders and MIDI bindings.

use fader_midi::MidiMap;
use serde::{Deserialize, Deserializer, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub library_dirs: Vec<PathBuf>,
    #[serde(default)]
    pub midi_map: MidiMap,
    /// Ask an FLkey to report its Shift, pad and transport buttons.
    #[serde(default = "enabled")]
    pub flkey_daw_mode: bool,
    /// Whether the singer hears their own voice from Fader.
    #[serde(default = "enabled")]
    pub voice_monitor: bool,
    /// Milliseconds a recorded vocal is moved earlier (or, below zero,
    /// later) on top of the delay Fader works out for itself.
    #[serde(default)]
    pub voice_timing: f32,
    /// The audio input to record and sing through; the system's default if
    /// none is picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<crate::inputs::InputChoice>,
    /// The amp to record; found by its name if none is picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guitar_input: Option<crate::inputs::InputChoice>,
    /// Whether the amp's panel is shown with the guitar strip.
    #[serde(default = "enabled")]
    pub amp_panel: bool,
    /// Whether the guitar is heard from Fader as well as from the amp.
    #[serde(default)]
    pub guitar_monitor: bool,
    /// Like `voice_timing`, for recorded guitar.
    #[serde(default)]
    pub guitar_timing: f32,
    /// Where the main window's panels are docked, written as RON (which,
    /// unlike JSON, keeps the NaN sizes egui_dock uses for unset areas). An
    /// unreadable layout falls back to the default.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "text_or_nothing"
    )]
    pub dock: Option<String>,
}

/// Reads a field that should be text, treating anything else (such as a
/// layout saved in an older format) as missing rather than failing the
/// whole settings file.
fn text_or_nothing<'de, D: Deserializer<'de>>(reader: D) -> Result<Option<String>, D::Error> {
    let value = serde_json::Value::deserialize(reader)?;
    Ok(value.as_str().map(str::to_owned))
}

fn enabled() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            library_dirs: Vec::new(),
            midi_map: MidiMap::default(),
            flkey_daw_mode: true,
            voice_monitor: true,
            voice_timing: 0.0,
            input: None,
            guitar_input: None,
            amp_panel: true,
            guitar_monitor: false,
            guitar_timing: 0.0,
            dock: None,
        }
    }
}

impl Config {
    /// Reads the saved settings; a missing or unreadable file gives defaults.
    pub fn load() -> Config {
        let mut config: Config = config_path()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        if config.library_dirs.is_empty() {
            config.library_dirs = default_library_dirs();
        }
        // The built-in kit lives in the home library; keep it browsable
        // even when the saved settings list other folders.
        if let Some(home) = home_library().filter(|d| d.is_dir()) {
            if !config.library_dirs.contains(&home) {
                config.library_dirs.insert(0, home);
            }
        }
        config
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path().ok_or("no home folder to save settings in")?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)
                .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        }
        fs::write(&path, text)
            .map_err(|e| format!("could not save settings to {}: {e}", path.display()))
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".config")))?;
    Some(base.join("fader").join("config.json"))
}

/// `~/Fader/Library`, where Fader keeps its own sounds.
pub fn home_library() -> Option<PathBuf> {
    home_dir().map(|home| home.join("Fader").join("Library"))
}

/// Writes any of Fader's own sounds missing from the home library, and
/// returns how many it wrote.
pub fn install_kit() -> Result<usize, String> {
    let library = home_library().ok_or("no home folder for the sample library")?;
    fader_engine::kit::install(&library)
}

/// The sample folder Fader starts with, `~/Fader/Library`, if it exists.
fn default_library_dirs() -> Vec<PathBuf> {
    home_library().into_iter().filter(|d| d.is_dir()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_in_an_old_format_does_not_lose_the_other_settings() {
        let text = r#"{"library_dirs":["/samples"],"flkey_daw_mode":false,"dock":{"surfaces":[]}}"#;
        let config: Config = serde_json::from_str(text).expect("config still reads");
        assert_eq!(config.library_dirs, vec![PathBuf::from("/samples")]);
        assert!(!config.flkey_daw_mode);
        assert!(config.voice_monitor, "older settings hear themselves");
        assert!(!config.guitar_monitor, "the amp is heard by itself");
        assert_eq!(config.dock, None);
    }

    #[test]
    fn a_saved_layout_reads_back() {
        let text = r#"{"dock":"(surfaces: [])"}"#;
        let config: Config = serde_json::from_str(text).unwrap();
        assert_eq!(config.dock.as_deref(), Some("(surfaces: [])"));
    }
}

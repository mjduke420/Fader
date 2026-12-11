//! Settings kept between runs: sample library folders and MIDI bindings.

use fader_midi::MidiMap;
use serde::{Deserialize, Serialize};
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

/// Sample folders that exist on this machine: `~/Fader/Library`.
fn default_library_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    dirs.extend(home_library());
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

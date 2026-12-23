//! Finding the plugins installed on this computer and the sounds they come
//! with.

use clack_extensions::preset_discovery::prelude::*;
use clack_host::prelude::*;
use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The command-line flag that makes Fader look inside one plugin file, print
/// what it finds and exit.
pub const SCAN_FLAG: &str = "--scan-plugin";
/// Marks the line with the answer, as plugins may print things of their own.
const ANSWER: &str = "FADER-PLUGINS ";
/// Longest a plugin file may take to say what is in it.
const PATIENCE: Duration = Duration::from_secs(60);
/// How deep plugin and sound folders are searched.
const MAX_DEPTH: usize = 8;
const MAX_SOUNDS: usize = 50_000;

/// A plugin that is installed here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub file: PathBuf,
    /// It plays notes, rather than changing sound sent through it.
    pub instrument: bool,
    /// The ready-made sounds it lists, in order of folder and name.
    pub sounds: Vec<Sound>,
}

/// One of a plugin's ready-made sounds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub name: String,
    /// The folder it is filed under, such as `Basses`.
    pub category: String,
    /// The file it is in; inside the plugin itself if there is none.
    pub file: Option<PathBuf>,
    /// Which sound of that file, when it holds several.
    pub key: Option<String>,
}

/// Where CLAP plugins are installed: the user's own first.
pub fn folders() -> Vec<PathBuf> {
    let extra = std::env::var_os("CLAP_PATH");
    let mut folders: Vec<PathBuf> = extra
        .iter()
        .flat_map(|paths| std::env::split_paths(paths))
        .collect();
    if cfg!(windows) {
        for (variable, below) in [
            ("LOCALAPPDATA", "Programs/Common/CLAP"),
            ("COMMONPROGRAMFILES", "CLAP"),
        ] {
            folders.extend(std::env::var_os(variable).map(|p| PathBuf::from(p).join(below)));
        }
    } else {
        folders.extend(std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".clap")));
        folders.push("/usr/local/lib/clap".into());
        folders.push("/usr/lib/clap".into());
    }
    folders
}

/// Every plugin file in `folders`, in order.
pub fn files(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for folder in folders {
        walk(folder, MAX_DEPTH, &mut |path| {
            if path.extension().is_some_and(|e| e == "clap") {
                found.push(path.to_path_buf());
            }
        });
    }
    found
}

/// Calls `each` with every file below `folder`, by name.
fn walk(folder: &Path, depth: usize, each: &mut dyn FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_file() {
            each(&path);
        } else if depth > 0 {
            walk(&path, depth - 1, each);
        }
    }
}

/// Looks inside every installed plugin, each in a process of its own started
/// from `program` (Fader itself). Returns what was found, and what went
/// wrong with any that would not open. The first copy of a plugin wins.
pub fn installed(program: &Path) -> (Vec<Found>, Vec<String>) {
    let (mut found, mut problems) = (Vec::<Found>::new(), Vec::new());
    for file in files(&folders()) {
        match ask(program, &file) {
            Ok(plugins) => {
                for plugin in plugins {
                    if found.iter().all(|f| f.id != plugin.id) {
                        found.push(plugin);
                    }
                }
            }
            Err(e) => {
                let name = file.file_name().unwrap_or(file.as_os_str());
                problems.push(format!("{} {e}", name.to_string_lossy()));
            }
        }
    }
    found.sort_by_key(|f| f.name.to_lowercase());
    (found, problems)
}

fn ask(program: &Path, file: &Path) -> Result<Vec<Found>, String> {
    let mut child = Command::new(program)
        .arg(SCAN_FLAG)
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not be checked: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("could not be checked")?;
    // Read on the side, so a full pipe never holds the plugin up.
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stdout.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("took too long to open".into());
            }
        }
    };
    let text = reader.join().unwrap_or_default();
    // The answer counts even if the plugin then crashed on its way out.
    match text.lines().find_map(|line| line.strip_prefix(ANSWER)) {
        Some(answer) => serde_json::from_str::<Result<Vec<Found>, String>>(answer)
            .map_err(|e| format!("gave an answer that makes no sense: {e}"))?,
        None => Err(format!("crashed when opened ({status})")),
    }
}

/// The other end of [`installed`]: what [`SCAN_FLAG`] prints.
pub fn answer(file: &Path) -> String {
    let answer = serde_json::to_string(&look_inside(file));
    format!("{ANSWER}{}", answer.unwrap_or_default())
}

fn text(s: Option<&CStr>) -> String {
    s.map(|s| s.to_string_lossy().trim().to_string())
        .unwrap_or_default()
}

pub(crate) fn host_info() -> Result<HostInfo, String> {
    HostInfo::new("Fader", "Fader", "", env!("CARGO_PKG_VERSION")).map_err(|e| e.to_string())
}

pub(crate) fn open(file: &Path) -> Result<PluginEntry, String> {
    // SAFETY: loading a plugin runs its code. Only files from the plugin
    // folders get here, which hold what the user chose to install; a project
    // names plugins by id, never by file.
    unsafe { PluginEntry::load(file) }.map_err(|e| format!("would not open: {e}"))
}

fn look_inside(file: &Path) -> Result<Vec<Found>, String> {
    let entry = open(file)?;
    let factory = entry.get_plugin_factory().ok_or("has no plugins in it")?;
    let mut found: Vec<Found> = factory
        .plugin_descriptors()
        .filter_map(|d| {
            let id = d.id()?.to_str().ok()?.to_string();
            Some(Found {
                name: Some(text(d.name()))
                    .filter(|n| !n.is_empty())
                    .unwrap_or(id.clone()),
                id,
                vendor: text(d.vendor()),
                file: file.to_path_buf(),
                instrument: d.features().any(|f| f == c"instrument"),
                sounds: Vec::new(),
            })
        })
        .collect();
    let only = (found.len() == 1).then(|| found[0].id.clone());
    for (id, sound) in sounds(&entry)? {
        // A sound that does not say whose it is belongs to a lone plugin.
        let id = id.or_else(|| only.clone());
        if let Some(plugin) = found.iter_mut().find(|f| Some(&f.id) == id.as_ref()) {
            plugin.sounds.push(sound);
        }
    }
    for plugin in &mut found {
        plugin
            .sounds
            .sort_by_cached_key(|s| (s.category.to_lowercase(), s.name.to_lowercase()));
    }
    Ok(found)
}

/// Where a plugin says its sounds are.
#[derive(Default)]
struct Places {
    extensions: Vec<String>,
    /// Each place's name, and its folder or file; none is inside the plugin.
    places: Vec<(String, Option<PathBuf>)>,
}

impl IndexerImpl for Places {
    fn declare_filetype(&mut self, kind: FileType) -> Result<(), HostError> {
        let extension = text(kind.file_extension);
        self.extensions
            .push(extension.trim_start_matches('.').to_lowercase());
        Ok(())
    }

    fn declare_location(&mut self, place: LocationInfo) -> Result<(), HostError> {
        let folder = place.location.file_path();
        self.places.push((
            text(Some(place.name)),
            folder.map(|p| PathBuf::from(p.to_string_lossy().into_owned())),
        ));
        Ok(())
    }

    fn declare_soundpack(&mut self, _: Soundpack) -> Result<(), HostError> {
        Ok(())
    }
}

/// Collects the sounds of one file.
struct Listing<'a> {
    category: &'a str,
    file: Option<&'a Path>,
    found: Vec<(Option<String>, Sound)>,
}

impl MetadataReceiverImpl for Listing<'_> {
    fn on_error(&mut self, _: i32, _: Option<&CStr>) {}

    fn begin_preset(&mut self, name: Option<&CStr>, key: Option<&CStr>) -> Result<(), HostError> {
        let stem = self.file.and_then(|f| f.file_stem());
        let name = Some(text(name))
            .filter(|n| !n.is_empty())
            .or_else(|| stem.map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let sound = Sound {
            name,
            category: self.category.to_string(),
            file: self.file.map(Path::to_path_buf),
            key: key.map(|k| k.to_string_lossy().into_owned()),
        };
        self.found.push((None, sound));
        Ok(())
    }

    fn add_plugin_id(&mut self, plugin: UniversalPluginId) {
        if let (b"clap", Some((id, _))) = (plugin.abi.to_bytes(), self.found.last_mut()) {
            id.get_or_insert_with(|| text(Some(plugin.id)));
        }
    }

    fn set_soundpack_id(&mut self, _: &CStr) {}
    fn set_flags(&mut self, _: Flags) {}
    fn add_creator(&mut self, _: &CStr) {}
    fn set_description(&mut self, _: &CStr) {}
    fn set_timestamps(&mut self, _: Option<Timestamp>, _: Option<Timestamp>) {}
    fn add_feature(&mut self, _: &CStr) {}
    fn add_extra_info(&mut self, _: &CStr, _: &CStr) {}
}

/// Every sound the plugins in `entry` list, with the id of the plugin each
/// belongs to where it says.
fn sounds(entry: &PluginEntry) -> Result<Vec<(Option<String>, Sound)>, String> {
    let mut all = Vec::new();
    let Some(factory) = entry.get_factory::<PresetDiscoveryFactory>() else {
        return Ok(all);
    };
    let info = host_info()?;
    for provider in &factory {
        let Some(id) = provider.id() else {
            continue;
        };
        let Ok(mut provider) = Provider::instantiate(Places::default(), entry, id, &info) else {
            continue;
        };
        let extensions = std::mem::take(&mut provider.indexer_mut().extensions);
        for (name, folder) in std::mem::take(&mut provider.indexer_mut().places) {
            let Some(folder) = folder else {
                let mut listing = Listing {
                    category: &name,
                    file: None,
                    found: Vec::new(),
                };
                provider.get_metadata(Location::Plugin, &mut listing);
                all.append(&mut listing.found);
                continue;
            };
            let mut files = Vec::new();
            if folder.is_file() {
                files.push(folder.clone());
            }
            walk(&folder, MAX_DEPTH, &mut |file| {
                let extension = file.extension().map(|e| e.to_string_lossy().to_lowercase());
                // An empty extension from the plugin stands for any file.
                if extensions
                    .iter()
                    .any(|e| e.is_empty() || Some(e) == extension.as_ref())
                {
                    files.push(file.to_path_buf());
                }
            });
            for file in files {
                if all.len() >= MAX_SOUNDS {
                    return Ok(all);
                }
                let Some(path) = file.to_str().and_then(|p| CString::new(p).ok()) else {
                    continue;
                };
                let category = category(&folder, &file, &name);
                let mut listing = Listing {
                    category: &category,
                    file: Some(&file),
                    found: Vec::new(),
                };
                provider.get_metadata(Location::File { path: &path }, &mut listing);
                all.append(&mut listing.found);
            }
        }
    }
    Ok(all)
}

/// What a sound file is filed under: its folders below the place it was
/// found in, or that place's own name at the top.
fn category(place: &Path, file: &Path, name: &str) -> String {
    let below = file
        .parent()
        .and_then(|folder| folder.strip_prefix(place).ok())
        .map(|p| {
            let parts: Vec<_> = p.iter().map(|part| part.to_string_lossy()).collect();
            parts.join(" / ")
        })
        .unwrap_or_default();
    if below.is_empty() {
        name.to_string()
    } else {
        below
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_are_filed_under_their_folders() {
        let place = Path::new("/p");
        let filed = |file: &str| category(place, Path::new(file), "Factory");
        assert_eq!(filed("/p/Basses/Deep.fxp"), "Basses");
        assert_eq!(filed("/p/Ann/Pads/Warm.fxp"), "Ann / Pads");
        assert_eq!(filed("/p/Init.fxp"), "Factory");
    }

    #[test]
    fn a_file_that_is_not_a_plugin_is_an_error() {
        let file =
            std::env::temp_dir().join(format!("fader-not-a-plugin-{}.clap", std::process::id()));
        std::fs::write(&file, "nothing").unwrap();
        let said = answer(&file);
        std::fs::remove_file(&file).unwrap();
        assert!(
            said.starts_with(ANSWER) && said.contains("would not open"),
            "{said}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_that_crashes_the_checker_is_reported() {
        let said = ask(Path::new("/bin/false"), Path::new("x.clap")).unwrap_err();
        assert!(said.contains("crashed"), "{said}");
    }
}

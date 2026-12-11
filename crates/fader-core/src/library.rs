//! The sample library: browsing folders of audio files and finding samples
//! again after a project has moved between machines.

use std::fs;
use std::path::{Path, PathBuf};

/// Formats the engine can decode.
pub const AUDIO_EXTENSIONS: [&str; 4] = ["wav", "flac", "ogg", "mp3"];

/// Upper bound on directory entries visited by one search.
const SEARCH_VISIT_LIMIT: usize = 200_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

/// Folders and audio files directly inside `dir`, folders first, sorted by
/// name. An unreadable folder lists as empty.
pub fn list_dir(dir: &Path) -> Vec<Entry> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = read
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let is_dir = path.is_dir();
            if !is_dir && !is_audio(&path) {
                return None;
            }
            let name = path.file_name()?.to_string_lossy().into_owned();
            Some(Entry { name, path, is_dir })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries
}

/// Audio files under `roots` whose file name contains every word of `query`
/// (case-insensitive), up to `limit` results.
pub fn search(roots: &[PathBuf], query: &str, limit: usize) -> Vec<PathBuf> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    walk_files(roots, |entry| {
        let name = entry.name.to_lowercase();
        if words.iter().all(|w| name.contains(w)) {
            found.push(entry.path);
        }
        found.len() < limit
    });
    found
}

/// The first file under `roots` with exactly this file name (case-insensitive).
pub fn find_by_name(roots: &[PathBuf], file_name: &str) -> Option<PathBuf> {
    let mut hit = None;
    walk_files(roots, |entry| {
        if entry.name.eq_ignore_ascii_case(file_name) {
            hit = Some(entry.path);
        }
        hit.is_none()
    });
    hit
}

/// Visits every audio file under `roots`, depth first, until `visit` returns
/// false or the visit limit is reached.
fn walk_files(roots: &[PathBuf], mut visit: impl FnMut(Entry) -> bool) {
    let mut visited = 0usize;
    let mut stack: Vec<PathBuf> = roots.iter().rev().cloned().collect();
    while let Some(dir) = stack.pop() {
        for entry in list_dir(&dir) {
            visited += 1;
            if visited > SEARCH_VISIT_LIMIT {
                return;
            }
            if entry.is_dir {
                stack.push(entry.path);
            } else if !visit(entry) {
                return;
            }
        }
    }
}

/// Finds a sample a project refers to. If the stored path no longer exists
/// (the project came from another machine, say Windows to Ubuntu), the tail
/// of the path is looked up under each library root, longest tail first.
pub fn resolve_sample(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    // Split on both separators: a Windows path is one opaque component on Linux.
    let text = path.to_string_lossy();
    let parts: Vec<&str> = text.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    for skip in 1..parts.len() {
        for root in roots {
            let candidate = parts[skip..]
                .iter()
                .fold(root.clone(), |acc, part| acc.join(part));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Whether `path` may be removed from the library: it must exist and sit
/// strictly inside `root` (Fader's own recordings, never a user's samples),
/// and be neither `root` nor one of the `protected` folders. Paths are
/// resolved first, so `..` and links cannot reach outside `root`.
pub fn removable(path: &Path, root: &Path, protected: &[PathBuf]) -> bool {
    let (Ok(path), Ok(root)) = (path.canonicalize(), root.canonicalize()) else {
        return false;
    };
    let is_protected = protected
        .iter()
        .filter_map(|p| p.canonicalize().ok())
        .any(|p| p == path);
    path != root && path.starts_with(&root) && !is_protected
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch folder under the system temp dir, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("fader-test-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, rel: &str) -> PathBuf {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"x").unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_things_strictly_inside_the_folder_are_removable() {
        let tmp = TempDir::new("removable");
        let take = tmp.file("Recordings/take_01.wav");
        let chop = tmp.file("Recordings/Chops/take_01/take_01_1.wav");
        let own = tmp.file("Drums/kick.wav");
        let recordings = tmp.0.join("Recordings");
        let protected = [recordings.join("Chops")];
        assert!(removable(&take, &recordings, &protected));
        assert!(removable(&chop, &recordings, &protected));
        assert!(removable(chop.parent().unwrap(), &recordings, &protected));
        // The folders themselves, and anything outside them, stay.
        assert!(!removable(&recordings, &recordings, &protected));
        assert!(!removable(
            &recordings.join("Chops"),
            &recordings,
            &protected
        ));
        assert!(!removable(&own, &recordings, &protected));
        // `..` cannot climb out of the folder.
        let sneaky = recordings.join("../Drums/kick.wav");
        assert!(!removable(&sneaky, &recordings, &protected));
        assert!(!removable(
            &recordings.join("missing.wav"),
            &recordings,
            &protected
        ));
    }

    #[test]
    fn is_audio_checks_extension_case_insensitively() {
        assert!(is_audio(Path::new("a/Kick.WAV")));
        assert!(is_audio(Path::new("loop.flac")));
        assert!(!is_audio(Path::new("preset.fst")));
        assert!(!is_audio(Path::new("noext")));
    }

    #[test]
    fn list_dir_puts_folders_first_and_skips_other_files() {
        let tmp = TempDir::new("list");
        tmp.file("b.wav");
        tmp.file("a.wav");
        tmp.file("notes.txt");
        tmp.file("Kicks/k.wav");
        let names: Vec<String> = list_dir(&tmp.0).into_iter().map(|e| e.name).collect();
        assert_eq!(names, vec!["Kicks", "a.wav", "b.wav"]);
    }

    #[test]
    fn list_dir_of_missing_folder_is_empty() {
        assert!(list_dir(Path::new("/definitely/not/here")).is_empty());
    }

    #[test]
    fn search_matches_all_words() {
        let tmp = TempDir::new("search");
        tmp.file("Drums/Kicks/808 Kick.wav");
        tmp.file("Drums/Kicks/909 Kick.wav");
        tmp.file("Drums/Snares/808 Snare.wav");
        let roots = vec![tmp.0.clone()];
        assert_eq!(search(&roots, "808 kick", 10).len(), 1);
        assert_eq!(search(&roots, "808", 10).len(), 2);
        assert_eq!(search(&roots, "808", 1).len(), 1);
        assert!(search(&roots, "  ", 10).is_empty());
    }

    #[test]
    fn find_by_name_ignores_case() {
        let tmp = TempDir::new("find");
        let kick = tmp.file("Drums/Kicks/808 Kick.wav");
        assert_eq!(
            find_by_name(std::slice::from_ref(&tmp.0), "808 kick.WAV"),
            Some(kick)
        );
        assert_eq!(find_by_name(std::slice::from_ref(&tmp.0), "nope.wav"), None);
    }

    #[test]
    fn resolve_sample_finds_a_windows_path_under_a_library_root() {
        let tmp = TempDir::new("resolve");
        let kick = tmp.file("Drums/Kicks/808 Kick.wav");
        let stored = Path::new(r"Q:\Some Other PC\Sample Packs\Drums\Kicks\808 Kick.wav");
        assert_eq!(
            resolve_sample(stored, std::slice::from_ref(&tmp.0)),
            Some(kick.clone())
        );
        assert_eq!(resolve_sample(&kick, &[]), Some(kick));
        assert_eq!(
            resolve_sample(Path::new("gone/missing.wav"), std::slice::from_ref(&tmp.0)),
            None
        );
    }
}

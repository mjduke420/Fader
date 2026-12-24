//! Stretched copies of recordings that follow the tempo, made on threads of
//! their own so the window never waits. Until one is ready the last copy, or
//! the recording itself, stands in: it keeps time but is off in pitch.

use fader_engine::Sample;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// A recording and its stretch, in ten-thousandths.
type Key = (PathBuf, u64);

fn key(path: &Path, ratio: f64) -> Key {
    (path.to_path_buf(), (ratio * 10_000.0).round() as u64)
}

pub struct Stretcher {
    ready: HashMap<Key, Arc<Sample>>,
    /// Copies asked for since [`Stretcher::forget_unused`] last ran.
    used: HashSet<Key>,
    /// One at a time for each recording: while the tempo is being dragged,
    /// only where it comes to rest matters.
    pending: HashSet<PathBuf>,
    sender: Sender<(Key, Sample)>,
    receiver: Receiver<(Key, Sample)>,
}

impl Default for Stretcher {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self {
            ready: HashMap::new(),
            used: HashSet::new(),
            pending: HashSet::new(),
            sender,
            receiver,
        }
    }
}

impl Stretcher {
    /// `source` at `ratio` times its length, or what there is meanwhile.
    /// With `now` it is made before this returns, for exporting.
    pub fn get(&mut self, path: &Path, source: &Arc<Sample>, ratio: f64, now: bool) -> Arc<Sample> {
        let wanted = key(path, ratio);
        if wanted.1 == 10_000 {
            return source.clone();
        }
        if let Some(found) = self.ready.get(&wanted) {
            self.used.insert(wanted);
            return found.clone();
        }
        if now {
            let made = Arc::new(source.stretched(ratio));
            self.used.insert(wanted.clone());
            self.ready.insert(wanted, made.clone());
            return made;
        }
        if self.pending.insert(path.to_path_buf()) {
            let (sender, source) = (self.sender.clone(), source.clone());
            let made_for = wanted.clone();
            std::thread::spawn(move || {
                // The window may have closed; nothing is waiting then.
                let _ = sender.send((made_for, source.stretched(ratio)));
            });
        }
        let nearest = self
            .ready
            .iter()
            .filter(|((of, _), _)| of == path)
            .min_by_key(|((_, stretch), _)| stretch.abs_diff(wanted.1));
        match nearest {
            Some((key, sample)) => {
                self.used.insert(key.clone());
                sample.clone()
            }
            None => source.clone(),
        }
    }

    /// Takes in finished copies; true if there were any.
    pub fn arrived(&mut self) -> bool {
        let mut any = false;
        while let Ok((key, sample)) = self.receiver.try_recv() {
            self.pending.remove(&key.0);
            self.used.insert(key.clone());
            self.ready.insert(key, Arc::new(sample));
            any = true;
        }
        any
    }

    /// Drops the copies nothing asked for since the last time.
    pub fn forget_unused(&mut self) {
        let used = std::mem::take(&mut self.used);
        self.ready.retain(|key, _| used.contains(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recording_stands_in_until_its_copy_is_ready() {
        let source = Arc::new(Sample {
            data: vec![0.1; 20_000],
            rate: 48_000,
            stretch: 1.0,
        });
        let path = Path::new("/a.wav");
        let mut stretcher = Stretcher::default();
        let get = |s: &mut Stretcher, ratio, now| s.get(path, &source, ratio, now);
        assert!(Arc::ptr_eq(&get(&mut stretcher, 1.0, false), &source));
        assert!(Arc::ptr_eq(&get(&mut stretcher, 1.5, false), &source));
        for _ in 0..200 {
            if stretcher.arrived() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let long = get(&mut stretcher, 1.5, false);
        assert_eq!(long.frames(), 15_000);
        // The next tempo: the last copy stands in, and an export waits.
        assert!(Arc::ptr_eq(&get(&mut stretcher, 1.6, false), &long));
        assert_eq!(get(&mut stretcher, 1.7, true).frames(), 17_000);
        stretcher.forget_unused();
        stretcher.forget_unused();
        assert!(stretcher.ready.is_empty());
    }
}

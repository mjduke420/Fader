//! Waveforms of patterns for live mode's decks. A pattern has no audio of
//! its own, so it is rendered once with the same engine as Export, on a
//! thread of its own so the window never waits, and boiled down to a peak
//! per column. Any change to the project renders it again.

use fader_engine::{render_offline, Snapshot};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// Columns in a waveform; the deck draws them stretched to its width.
pub const COLUMNS: usize = 480;
/// A lower rate than playback: plenty for a picture, and quicker to render.
const RENDER_RATE: u32 = 22_050;

/// The loudest sample in each of `columns` equal slices of interleaved
/// stereo audio.
pub fn peaks(audio: &[f32], columns: usize) -> Vec<f32> {
    let frames = audio.len() / 2;
    if frames == 0 || columns == 0 {
        return vec![0.0; columns];
    }
    (0..columns)
        .map(|column| {
            let from = (column * frames / columns).min(frames - 1);
            let to = ((column + 1) * frames / columns).clamp(from + 1, frames);
            audio[from * 2..to * 2]
                .iter()
                .fold(0.0f32, |peak, s| peak.max(s.abs()))
        })
        .collect()
}

type Rendered = (u64, usize, Vec<f32>);

/// Rendered waveforms for the project as it is now, and those on the way.
pub struct Waveforms {
    /// Which version of the project the waveforms below belong to.
    generation: u64,
    ready: HashMap<usize, Arc<Vec<f32>>>,
    pending: HashSet<usize>,
    sender: Sender<Rendered>,
    receiver: Receiver<Rendered>,
}

impl Default for Waveforms {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self {
            generation: 0,
            ready: HashMap::new(),
            pending: HashSet::new(),
            sender,
            receiver,
        }
    }
}

impl Waveforms {
    /// A pattern's waveform for project version `generation`, if rendered.
    /// Otherwise starts rendering it with the snapshot `make` gives, and
    /// returns `None` until it is done.
    pub fn get(
        &mut self,
        generation: u64,
        pattern: usize,
        make: impl FnOnce() -> Snapshot,
    ) -> Option<Arc<Vec<f32>>> {
        if generation != self.generation {
            // The project changed: everything is redrawn from the new one.
            self.generation = generation;
            self.ready.clear();
            self.pending.clear();
        }
        while let Ok((made_for, done, peaks)) = self.receiver.try_recv() {
            if made_for == self.generation {
                self.pending.remove(&done);
                self.ready.insert(done, Arc::new(peaks));
            }
        }
        if let Some(found) = self.ready.get(&pattern) {
            return Some(found.clone());
        }
        if self.pending.insert(pattern) {
            let snapshot = make();
            let sender = self.sender.clone();
            std::thread::spawn(move || {
                let audio = render_offline(snapshot, RENDER_RATE, false, pattern, 0.0);
                // The window may have closed; nothing is waiting then.
                let _ = sender.send((generation, pattern, peaks(&audio, COLUMNS)));
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_take_the_loudest_sample_of_each_slice() {
        // Four frames of stereo: quiet, loud on the right, silent, loud negative.
        let audio = [0.1, 0.0, 0.2, 0.9, 0.0, 0.0, -0.7, 0.3];
        assert_eq!(peaks(&audio, 2), vec![0.9, 0.7]);
        assert_eq!(peaks(&audio, 4), vec![0.1, 0.9, 0.0, 0.7]);
    }

    #[test]
    fn more_columns_than_frames_and_no_audio_still_give_every_column() {
        let audio = [0.5, 0.5];
        assert_eq!(peaks(&audio, 3), vec![0.5; 3]);
        assert_eq!(peaks(&[], 3), vec![0.0; 3]);
    }

    #[test]
    fn a_rendered_pattern_arrives_and_a_project_change_starts_over() {
        let mut project = fader_core::Project::new();
        project.add_channel(fader_core::Channel::synth("Synth"));
        project.toggle_step(0, 0, 0);
        let make = || Snapshot::new(project.clone(), vec![None]);
        let mut waves = Waveforms::default();
        assert!(waves.get(1, 0, make).is_none(), "starts rendering");
        let mut found = None;
        for _ in 0..200 {
            found = waves.get(1, 0, make);
            if found.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let found = found.expect("rendered within two seconds");
        assert_eq!(found.len(), COLUMNS);
        assert!(found.iter().any(|&p| p > 0.01), "the synth note shows");
        assert!(
            waves.get(2, 0, make).is_none(),
            "a new project renders again"
        );
    }
}

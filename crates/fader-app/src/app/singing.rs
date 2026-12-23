//! Singing along: opening the microphone into the engine, recording the
//! voice, and making each take a pattern.

use super::audio_tools::recordings_dir;
use super::*;
use crate::inputs::InputChoice;
use crate::mic_test::MicTest;
use crate::recorder::next_free_path;
use crate::voice::Microphone;
use fader_core::singing::{AddedVocal, VocalPlace};
use fader_core::TICKS_PER_BAR;
use fader_engine::{TakeProgress, VoiceTake};

impl FaderApp {
    /// Opens the voice strip and the microphone with it, or closes both, so
    /// the microphone is never on out of sight.
    pub fn toggle_voice(&mut self) {
        if self.voice.take().is_some() {
            self.send(Command::SetMic(None));
            self.view.status = "Microphone off.".to_string();
            return;
        }
        match Microphone::open(self.config.input.as_ref()) {
            Ok((microphone, feed)) => {
                self.view.status = format!(
                    "Singing through {}. Wear headphones, or it will hear the speakers.",
                    microphone.device
                );
                self.send(Command::SetMonitor(self.config.voice_monitor));
                self.send(Command::SetMic(Some(Box::new(feed))));
                self.voice = Some(microphone);
            }
            Err(e) => self.view.status = format!("Could not open the microphone: {e}"),
        }
    }

    /// Opens the microphone test, or closes it.
    pub fn toggle_mic_test(&mut self) {
        self.mic_test = match self.mic_test {
            Some(_) => None,
            None => Some(MicTest::open(self.config.input.as_ref())),
        };
    }

    /// Records and sings through another input from now on.
    pub fn choose_input(&mut self, choice: Option<InputChoice>) {
        self.config.input = choice;
        self.save_config();
        if self.voice.is_some() {
            // Off and on again, through the new one.
            self.toggle_voice();
            self.toggle_voice();
        }
    }

    /// True while the keyboard plays the vocoder instead of a channel.
    pub fn vocoder_plays(&self) -> bool {
        self.voice.is_some() && self.project.voice.vocoder.on
    }

    /// Records the voice from the next line, or cancels a take.
    pub fn toggle_voice_take(&mut self) {
        let Some(microphone) = &self.voice else {
            self.view.status = "Press Voice first, to turn the microphone on.".to_string();
            return;
        };
        if self.shared.voice.take.progress() != TakeProgress::Idle {
            self.send(Command::CancelVoice);
            return;
        }
        let bars = self.project.voice.take_bars;
        let delay = self.output_delay + microphone.delay + self.config.voice_timing / 1000.0;
        let take = VoiceTake::new(bars, delay, self.fx_rate);
        self.send(Command::RecordVoice(Box::new(take)));
        let line = if self.view.live {
            "at the next launch line"
        } else if self.view.song_mode {
            "at the next bar"
        } else {
            "when the pattern starts again"
        };
        let plural = if bars == 1 { "" } else { "s" };
        self.view.status = format!("Get ready: recording {bars} bar{plural} {line}.");
    }

    /// A take came back from the engine: saves it and makes it a pattern.
    pub(super) fn finish_voice_take(&mut self, take: &VoiceTake) {
        if !take.finished {
            self.view.status = "Voice recording cancelled.".to_string();
            return;
        }
        self.view.status = match self.save_vocal(take) {
            // Exact silence: the pattern is there, but there is nothing in it.
            Ok(_) if take.audio.iter().all(|s| *s == 0.0) && !self.vocoder_plays() => {
                crate::mic_test::NOTHING_RECORDED.to_string()
            }
            Ok(text) => text,
            Err(e) => format!("Voice recording not saved: {e}"),
        };
        self.browser.refresh();
    }

    fn save_vocal(&mut self, take: &VoiceTake) -> Result<String, String> {
        let folder = recordings_dir().ok_or("there is no home folder to save it in")?;
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("could not create {}: {e}", folder.display()))?;
        let path = next_free_path(&folder, "Vocal");
        write_wav(&path, &take.stereo(self.fx_rate), self.fx_rate as u32)?;
        let name = path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Vocal".to_string());
        let place = if self.view.live {
            VocalPlace::Live
        } else if self.view.song_mode {
            VocalPlace::Song {
                bar: take.start / TICKS_PER_BAR,
            }
        } else {
            VocalPlace::Pattern
        };
        let added = self
            .project
            .add_vocal(&name, path.clone(), take.bars, place)
            .ok_or_else(|| format!("the project is full; the take is in {}", path.display()))?;
        if self.view.live {
            self.view.live_browse = added.pattern;
            self.view.live_browse_moved = true;
        }
        Ok(where_it_went(&name, place, &added))
    }
}

/// Tells the singer where to find their new pattern.
fn where_it_went(name: &str, place: VocalPlace, added: &AddedVocal) -> String {
    match (place, added.pad, added.track) {
        (VocalPlace::Live, Some((deck, pad)), _) => {
            let deck = ["A", "B"].get(deck).unwrap_or(&"?");
            format!("{name} is a new pattern, on deck {deck}, pad {}.", pad + 1)
        }
        (VocalPlace::Live, None, _) => {
            format!("{name} is a new pattern. Every pad is taken: press Load to put it on one.")
        }
        (VocalPlace::Song { bar }, _, Some(track)) => format!(
            "{name} is a new pattern, on the playlist at bar {}, track {}.",
            bar + 1,
            track + 1
        ),
        _ => format!("{name} is a new pattern: put it on the playlist, or on a pad in live mode."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_singer_is_told_where_the_take_went() {
        let added = |pad, track| AddedVocal {
            pattern: 1,
            channel: 5,
            pad,
            track,
        };
        let live = where_it_went("Vocal 001", VocalPlace::Live, &added(Some((1, 2)), None));
        assert!(live.contains("deck B, pad 3"), "{live}");
        let song = VocalPlace::Song { bar: 4 };
        let song = where_it_went("Vocal 001", song, &added(None, Some(0)));
        assert!(song.contains("bar 5, track 1"), "{song}");
        let full = where_it_went("Vocal 001", VocalPlace::Live, &added(None, None));
        assert!(full.contains("Every pad is taken"), "{full}");
    }
}

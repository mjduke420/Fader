//! Singing or playing guitar along: opening the microphone or the amp into
//! the engine, recording it, and making each take a pattern.

use super::audio_tools::recordings_dir;
use super::*;
use crate::inputs::{self, InputChoice};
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
        // The engine takes one input at a time.
        if self.guitar.is_some() {
            self.toggle_guitar();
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

    /// The amp to use: the one picked, or one found by its name.
    pub fn amp_choice(&self) -> Option<InputChoice> {
        let picked = self.config.guitar_input.clone();
        picked.or_else(|| inputs::find_amp(&inputs::list()).cloned())
    }

    /// Opens the guitar strip and the amp with it, or closes both. Without
    /// an amp it asks for the input instead.
    pub fn toggle_guitar(&mut self) {
        if self.guitar.take().is_some() {
            self.send(Command::SetMic(None));
            self.view.status = "Guitar off.".to_string();
            return;
        }
        let Some(choice) = self.amp_choice() else {
            self.view.status =
                "No amp found. Plug it in by USB and press Rescan, or pick its input.".to_string();
            self.mic_test = Some(MicTest::open_amp(None));
            return;
        };
        match Microphone::open_amp(&choice) {
            Ok((amp, feed)) => {
                if self.voice.is_some() {
                    self.toggle_voice();
                }
                self.view.status = format!("Playing through {}.", amp.device);
                self.send(Command::SetMonitor(self.config.guitar_monitor));
                self.send(Command::SetMic(Some(Box::new(feed))));
                self.guitar = Some(amp);
            }
            Err(e) => {
                self.view.status = format!("Could not open the amp: {e}");
                self.mic_test = Some(MicTest::open_amp(Some(&choice)));
            }
        }
    }

    /// Opens the amp's sound again once it is back, after it was switched
    /// off or unplugged with the guitar strip open.
    pub(super) fn find_lost_amp(&mut self) {
        const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);
        let lost = self.guitar.as_ref().is_some_and(|amp| amp.is_lost());
        if !lost || self.amp_looked_for.elapsed() < LOOK_AGAIN {
            return;
        }
        let found = self
            .amp_choice()
            .and_then(|choice| Microphone::open_amp(&choice).ok());
        if let Some((amp, feed)) = found {
            self.view.status = format!("{} is back.", amp.device);
            self.send(Command::SetMic(Some(Box::new(feed))));
            self.guitar = Some(amp);
        }
        self.amp_looked_for = std::time::Instant::now();
    }

    /// Opens the microphone test, or closes it.
    pub fn toggle_mic_test(&mut self) {
        self.mic_test = match &self.mic_test {
            Some(test) if !test.for_amp => None,
            _ => Some(MicTest::open(self.config.input.as_ref())),
        };
    }

    /// The same window for the amp.
    pub fn toggle_amp_test(&mut self) {
        self.mic_test = match &self.mic_test {
            Some(test) if test.for_amp => None,
            _ => Some(MicTest::open_amp(self.amp_choice().as_ref())),
        };
    }

    /// Plays the guitar through another input from now on.
    pub fn choose_amp(&mut self, choice: Option<InputChoice>) {
        self.config.guitar_input = choice;
        self.save_config();
        if self.guitar.is_some() {
            // Off and on again, through the new one.
            self.toggle_guitar();
        }
        self.toggle_guitar();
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

    /// Records the voice or the guitar, whichever is open, from the next
    /// line, or cancels a take.
    pub fn toggle_take(&mut self) {
        let Some(input) = self.guitar.as_ref().or(self.voice.as_ref()) else {
            self.view.status = "Turn on Voice or Guitar in Record first.".to_string();
            return;
        };
        if self.shared.voice.take.progress() != TakeProgress::Idle {
            self.send(Command::CancelVoice);
            return;
        }
        let delay = self.output_delay + input.delay;
        let (bars, take) = if self.guitar.is_some() {
            let bars = self.project.guitar.take_bars;
            let delay = delay + self.config.guitar_timing / 1000.0;
            (bars, VoiceTake::guitar(bars, delay, self.fx_rate))
        } else {
            let bars = self.project.voice.take_bars;
            let delay = delay + self.config.voice_timing / 1000.0;
            (bars, VoiceTake::new(bars, delay, self.fx_rate))
        };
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
    pub(super) fn finish_take_from_engine(&mut self, take: &VoiceTake) {
        let kind = if take.is_guitar() { "Guitar" } else { "Voice" };
        if !take.finished {
            self.view.status = format!("{kind} recording cancelled.");
            self.take.clear();
            return;
        }
        self.view.status = match self.save_vocal(take) {
            // Exact silence: the pattern is there, but there is nothing in it.
            Ok(_) if take.is_guitar() && take.is_silent() => {
                crate::mic_test::NO_GUITAR_RECORDED.to_string()
            }
            Ok(_) if take.is_silent() && !self.vocoder_plays() => {
                crate::mic_test::NOTHING_RECORDED.to_string()
            }
            Ok(text) => text,
            Err(e) => format!("{kind} recording not saved: {e}"),
        };
        self.browser.refresh();
    }

    fn save_vocal(&mut self, take: &VoiceTake) -> Result<String, String> {
        let folder = recordings_dir().ok_or("there is no home folder to save it in")?;
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("could not create {}: {e}", folder.display()))?;
        let kind = if take.is_guitar() { "Guitar" } else { "Vocal" };
        let path = next_free_path(&folder, kind);
        write_wav(&path, &take.stereo(self.fx_rate), self.fx_rate as u32)?;
        let name = path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| kind.to_string());
        let place = if self.view.live {
            VocalPlace::Live
        } else if self.view.song_mode {
            VocalPlace::Song {
                bar: take.start / TICKS_PER_BAR,
            }
        } else {
            VocalPlace::Pattern
        };
        let added = if take.is_guitar() {
            self.project
                .add_guitar(&name, path.clone(), take.bars, place)
        } else {
            self.project
                .add_vocal(&name, path.clone(), take.bars, place)
        };
        let added = added
            .ok_or_else(|| format!("the project is full; the take is in {}", path.display()))?;
        self.take.made = Some(crate::record::Made {
            name: name.clone(),
            pattern: added.pattern,
            channel: added.channel,
        });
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
            format!("{name} is a new pattern. Every pad is taken: press Load pads in Live to put it on one.")
        }
        (VocalPlace::Song { bar }, _, Some(track)) => format!(
            "{name} is a new pattern, on the playlist at bar {}, track {}.",
            bar + 1,
            track + 1
        ),
        _ => format!(
            "{name} is a new pattern: put it on the playlist in Arrange, or on a pad in Live."
        ),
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

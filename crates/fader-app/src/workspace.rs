//! The five workspaces, each with one main job, and what the Play button
//! plays. Going to Write or Arrange also picks what plays, but never
//! changes the music while it is running.

use crate::app::{FaderApp, View};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Workspace {
    /// One pattern: the channel rack over the piano roll.
    #[default]
    Write,
    /// The song: patterns and recordings along the playlist.
    Arrange,
    /// The mixer, and the chosen track's effects.
    Mix,
    /// The voice or the guitar.
    Record,
    /// Two decks.
    Live,
}

impl Workspace {
    pub const ALL: [Workspace; 5] = [
        Workspace::Write,
        Workspace::Arrange,
        Workspace::Mix,
        Workspace::Record,
        Workspace::Live,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Workspace::Write => "Write",
            Workspace::Arrange => "Arrange",
            Workspace::Mix => "Mix",
            Workspace::Record => "Record",
            Workspace::Live => "Live",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Workspace::Write => "Make a pattern: steps, notes and sounds (F6)",
            Workspace::Arrange => "Put patterns and recordings in order on the playlist (F5)",
            Workspace::Mix => "Levels, effects and routing (F9)",
            Workspace::Record => "Record your voice or guitar in time with the music (F10)",
            Workspace::Live => "Play patterns on two decks (F11)",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|w| w.label().eq_ignore_ascii_case(name))
    }
}

/// What the Play button plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Pattern,
    Song,
    Decks,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Pattern, Source::Song, Source::Decks];

    pub fn label(self) -> &'static str {
        match self {
            Source::Pattern => "Pattern",
            Source::Song => "Song",
            Source::Decks => "Decks",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Source::Pattern => "Play the current pattern, over and over (L)",
            Source::Song => "Play the playlist (L)",
            Source::Decks => "Play the live decks",
        }
    }
}

impl View {
    pub fn source(&self) -> Source {
        match (self.live, self.song_mode) {
            (true, _) => Source::Decks,
            (false, true) => Source::Song,
            (false, false) => Source::Pattern,
        }
    }

    /// Picks what plays. The Live workspace is only for the decks, so
    /// picking something else leaves it.
    pub fn set_source(&mut self, source: Source) {
        self.live = source == Source::Decks;
        if !self.live {
            self.song_mode = source == Source::Song;
        }
        self.source_waits = false;
        if !self.live && self.workspace == Workspace::Live {
            self.workspace = if self.song_mode {
                Workspace::Arrange
            } else {
                Workspace::Write
            };
        }
    }

    fn go(&mut self, to: Workspace, playing: bool) {
        self.workspace = to;
        let wanted = match to {
            Workspace::Write => Source::Pattern,
            Workspace::Arrange => Source::Song,
            Workspace::Live => Source::Decks,
            Workspace::Mix | Workspace::Record => return,
        };
        let switches_now = !playing || wanted == Source::Decks || self.live;
        if switches_now {
            self.set_source(wanted);
        } else {
            self.source_waits = self.source() != wanted;
        }
    }

    /// The music has stopped: Play now plays what this workspace is for, if
    /// that had to wait.
    pub fn settle_source(&mut self) {
        if std::mem::take(&mut self.source_waits) {
            match self.workspace {
                Workspace::Write => self.set_source(Source::Pattern),
                Workspace::Arrange => self.set_source(Source::Song),
                Workspace::Mix | Workspace::Record | Workspace::Live => {}
            }
        }
    }
}

impl FaderApp {
    /// Goes to a workspace.
    pub fn go(&mut self, to: Workspace) {
        let playing = self.is_playing();
        self.view.go(to, playing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_picks_what_plays_when_nothing_is_playing() {
        let mut view = View::new(String::new());
        view.go(Workspace::Arrange, false);
        assert_eq!(view.source(), Source::Song);
        view.go(Workspace::Mix, false);
        assert_eq!(view.source(), Source::Song, "the mixer is for any of them");
        view.go(Workspace::Write, false);
        assert_eq!(view.source(), Source::Pattern);
    }

    #[test]
    fn looking_at_a_pattern_does_not_interrupt_the_song() {
        let mut view = View::new(String::new());
        view.go(Workspace::Arrange, false);
        view.go(Workspace::Write, true);
        assert_eq!(view.source(), Source::Song);
        view.settle_source();
        assert_eq!(view.source(), Source::Pattern, "once it is stopped");
        // A choice made by hand stays.
        view.go(Workspace::Arrange, false);
        view.go(Workspace::Write, true);
        view.set_source(Source::Song);
        view.settle_source();
        assert_eq!(view.source(), Source::Song);
    }

    #[test]
    fn live_plays_the_decks_and_they_go_on_while_recording() {
        let mut view = View::new(String::new());
        view.go(Workspace::Live, true);
        assert_eq!(view.source(), Source::Decks);
        view.go(Workspace::Record, true);
        assert_eq!(view.source(), Source::Decks);
        view.go(Workspace::Live, true);
        view.set_source(Source::Song);
        assert_eq!(view.workspace, Workspace::Arrange);
    }

    #[test]
    fn workspaces_are_found_by_name() {
        for workspace in Workspace::ALL {
            assert_eq!(Workspace::from_name(workspace.label()), Some(workspace));
        }
        assert_eq!(Workspace::from_name("mix"), Some(Workspace::Mix));
        assert_eq!(Workspace::from_name("nowhere"), None);
    }
}

//! The docked main window: every panel (browser, playlist, channel rack,
//! piano roll, mixer, channel settings, FLkey) is a tab in one layout. Drag a
//! tab by its title to dock it elsewhere or float it over the others, drag
//! the gaps between panels to resize them. The layout is remembered between
//! runs.

use crate::app::FaderApp;
use crate::{browser, flkey, mixer, panels, piano_roll, playlist, rack};
use eframe::egui::{self, WidgetText};
use egui_dock::{DockArea, DockState, NodeIndex, Style, TabViewer};
use serde::{Deserialize, Serialize};

/// A panel of the main window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Panel {
    Browser,
    Playlist,
    Rack,
    PianoRoll,
    Mixer,
    Channel,
    Flkey,
}

impl Panel {
    pub const ALL: [Panel; 7] = [
        Panel::Browser,
        Panel::Playlist,
        Panel::Rack,
        Panel::PianoRoll,
        Panel::Mixer,
        Panel::Channel,
        Panel::Flkey,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Panel::Browser => "Browser",
            Panel::Playlist => "Playlist",
            Panel::Rack => "Channel rack",
            Panel::PianoRoll => "Piano roll",
            Panel::Mixer => "Mixer",
            Panel::Channel => "Channel",
            Panel::Flkey => "FLkey",
        }
    }

    /// Panels that scroll their own contents get no extra scroll bars.
    fn scrolls_itself(self) -> bool {
        matches!(
            self,
            Panel::Browser | Panel::Playlist | Panel::PianoRoll | Panel::Mixer
        )
    }
}

/// The layout Fader starts with: browser on the left, playlist and channel
/// rack stacked in the middle with the FLkey and channel settings beside
/// them, the piano roll under all three, and the mixer across the bottom.
pub fn default_layout() -> DockState<Panel> {
    let mut state = DockState::new(vec![Panel::Playlist]);
    let surface = state.main_surface_mut();
    let [main, _mixer] = surface.split_below(NodeIndex::root(), 0.76, vec![Panel::Mixer]);
    let [main, _browser] = surface.split_left(main, 0.15, vec![Panel::Browser]);
    let [top, _piano] = surface.split_below(main, 0.58, vec![Panel::PianoRoll]);
    let [top, side] = surface.split_right(top, 0.78, vec![Panel::Flkey]);
    surface.split_below(side, 0.5, vec![Panel::Channel]);
    surface.split_below(top, 0.4, vec![Panel::Rack]);
    state
}

/// A layout as text, for the settings file.
pub fn to_text(state: &DockState<Panel>) -> Result<String, String> {
    ron::to_string(state).map_err(|e| e.to_string())
}

/// A layout read back from the settings file; `None` if it cannot be read
/// or holds no panels, so the default is used instead.
pub fn from_text(text: &str) -> Option<DockState<Panel>> {
    let state: DockState<Panel> = ron::from_str(text).ok()?;
    let complete = state.iter_all_tabs().count() > 0;
    complete.then_some(state)
}

/// Which panels a layout holds.
pub fn contains(state: &DockState<Panel>, panel: Panel) -> bool {
    state.find_tab(&panel).is_some()
}

/// Adds or removes panels so the layout matches what the view wants shown.
/// A panel shown again goes back beside whatever was last focused.
pub fn reconcile(state: &mut DockState<Panel>, wanted: impl Fn(Panel) -> bool) {
    for panel in Panel::ALL {
        match (wanted(panel), state.find_tab(&panel)) {
            (true, None) => state.push_to_focused_leaf(panel),
            (false, Some(place)) => {
                state.remove_tab(place);
            }
            _ => {}
        }
    }
}

struct Panels<'a> {
    app: &'a mut FaderApp,
}

impl TabViewer for Panels<'_> {
    type Tab = Panel;

    fn title(&mut self, tab: &mut Panel) -> WidgetText {
        match tab {
            Panel::PianoRoll => {
                let channel = self
                    .app
                    .project
                    .channels
                    .get(self.app.view.selected)
                    .map_or("no channel", |c| c.name.as_str());
                format!("Piano roll · {channel}").into()
            }
            other => other.title().into(),
        }
    }

    fn id(&mut self, tab: &mut Panel) -> egui::Id {
        egui::Id::new(("dock_panel", *tab))
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Panel) {
        match tab {
            Panel::Browser => browser::panel(self.app, ui),
            Panel::Playlist => playlist::panel(self.app, ui),
            Panel::Rack => rack::panel(self.app, ui),
            Panel::PianoRoll => piano_roll::panel(self.app, ui),
            Panel::Mixer => mixer::panel(self.app, ui),
            Panel::Channel => panels::channel_panel(self.app, ui),
            Panel::Flkey => flkey::panel(self.app, ui),
        }
    }

    fn on_close(&mut self, tab: &mut Panel) -> bool {
        *self.app.view.shown_mut(*tab) = false;
        true
    }

    fn scroll_bars(&self, tab: &Panel) -> [bool; 2] {
        let own = tab.scrolls_itself();
        [!own, !own]
    }
}

/// Draws the docked panels in the space the toolbar and status bar leave.
pub fn show(app: &mut FaderApp, ctx: &egui::Context) {
    let mut state = std::mem::replace(&mut app.dock, DockState::new(Vec::new()));
    reconcile(&mut state, |panel| app.view.shown(panel));
    let mut style = Style::from_egui(ctx.style().as_ref());
    style.separator.width = 4.0;
    style.main_surface_border_stroke = egui::Stroke::NONE;
    DockArea::new(&mut state)
        .style(style)
        .show(ctx, &mut Panels { app });
    app.dock = state;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_holds_every_panel_once() {
        let state = default_layout();
        for panel in Panel::ALL {
            assert!(contains(&state, panel), "{panel:?} missing");
        }
        assert_eq!(state.iter_all_tabs().count(), Panel::ALL.len());
    }

    #[test]
    fn reconcile_adds_and_removes_panels_to_match_the_view() {
        let mut state = default_layout();
        reconcile(&mut state, |panel| panel != Panel::Mixer);
        assert!(!contains(&state, Panel::Mixer));
        assert!(contains(&state, Panel::Rack));
        reconcile(&mut state, |_| true);
        assert!(contains(&state, Panel::Mixer));
        assert_eq!(state.iter_all_tabs().count(), Panel::ALL.len());
    }

    #[test]
    fn layout_survives_a_json_round_trip() {
        let state = default_layout();
        let text = to_text(&state).unwrap();
        let back = from_text(&text).expect("layout reads back");
        assert_eq!(back.iter_all_tabs().count(), Panel::ALL.len());
        assert!(from_text("not a layout").is_none());
    }
}

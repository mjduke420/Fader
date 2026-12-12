//! The mixer's routing map: under the faders, a line for every channel that
//! plays into another one (side chained), from the channel down, along a
//! lane of its own, and up into the channel it plays into.

use crate::gauges;
use eframe::egui::{self, pos2, vec2, Color32, Rect, Shape, Stroke};
use fader_core::Project;
use std::collections::HashMap;

/// Space between lanes, and above the first and below the last.
const LANE: f32 = 9.0;
const MARGIN: f32 = 8.0;
const LINE_WIDTH: f32 = 2.0;
const ARROW: f32 = 5.0;
/// The map never takes more than this, however many routes there are.
const MAX_HEIGHT: f32 = 120.0;

/// One channel playing into another (not the master).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub from: usize,
    pub to: usize,
}

/// Every side chain in the mixer, in the order of the channels sending.
pub fn routes(project: &Project) -> Vec<Route> {
    project
        .mixer
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(from, track)| track.output != 0 && track.output != *from)
        .map(|(from, track)| Route {
            from,
            to: track.output,
        })
        .collect()
}

/// How tall the map is for `count` routes; nothing when there are none.
pub fn height(count: usize) -> f32 {
    if count == 0 {
        0.0
    } else {
        (2.0 * MARGIN + (count - 1) as f32 * LANE).min(MAX_HEIGHT)
    }
}

/// Draws the routes in `rect`, each in its sending channel's colour, given
/// where each channel's strip sits across.
pub fn draw(
    painter: &egui::Painter,
    rect: Rect,
    routes: &[Route],
    centres: &HashMap<usize, f32>,
    colour_of: impl Fn(usize) -> Color32,
) {
    let lanes = routes.len().max(1);
    let lane_gap = ((rect.height() - 2.0 * MARGIN) / (lanes - 1).max(1) as f32).min(LANE);
    for (lane, route) in routes.iter().enumerate() {
        let (Some(&from), Some(&to)) = (centres.get(&route.from), centres.get(&route.to)) else {
            continue;
        };
        let y = rect.top() + MARGIN + lane as f32 * lane_gap;
        let colour = colour_of(route.from);
        let stroke = Stroke::new(LINE_WIDTH, colour);
        // Out of the bottom of the sending strip, across, up into the other.
        let points = vec![
            pos2(from, rect.top()),
            pos2(from, y),
            pos2(to, y),
            pos2(to, rect.top() + ARROW),
        ];
        painter.add(Shape::line(points, stroke));
        painter.circle_filled(pos2(from, rect.top() + 1.0), LINE_WIDTH + 1.0, colour);
        let tip = pos2(to, rect.top());
        painter.add(Shape::convex_polygon(
            vec![
                tip,
                tip + vec2(-ARROW, ARROW * 1.4),
                tip + vec2(ARROW, ARROW * 1.4),
            ],
            colour,
            Stroke::NONE,
        ));
        gauges::glow(
            painter,
            Rect::from_two_pos(pos2(from, y), pos2(to, y)).expand(1.0),
            1.0,
            colour,
            4.0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_channels_playing_into_another_channel_are_routes() {
        let mut p = Project::new();
        p.route_track(1, 3);
        p.route_track(2, 3);
        assert_eq!(
            routes(&p),
            vec![Route { from: 1, to: 3 }, Route { from: 2, to: 3 }]
        );
        p.route_track(1, 0);
        assert_eq!(routes(&p), vec![Route { from: 2, to: 3 }], "back to master");
    }

    #[test]
    fn the_map_takes_room_only_when_there_are_routes() {
        assert_eq!(height(0), 0.0);
        assert!(height(1) > 0.0);
        assert!(height(3) > height(1));
        assert!(height(500) <= MAX_HEIGHT);
    }
}

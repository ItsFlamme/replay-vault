//! The default look's icons, drawn as thin lines on a 24-unit grid.

use crate::*;

/// One stroke of an icon, in grid units.
pub(crate) enum Stroke {
    Line(&'static [[f32; 2]]),
    /// A line back to its start.
    Loop(&'static [[f32; 2]]),
    Circle([f32; 2], f32),
    /// Part of a circle: its middle, radius, and from and to in degrees, clockwise from the right.
    Arc([f32; 2], f32, f32, f32),
    /// A dot as wide as the lines.
    Dot([f32; 2]),
    /// A filled shape with no corner pointing inward.
    Fill(&'static [[f32; 2]]),
}

use Stroke::{Arc as Curve, Circle, Dot, Fill, Line, Loop};

pub(crate) type Glyph = &'static [Stroke];

pub(crate) const SIDEBAR: Glyph = &[Loop(&[[3.0, 4.0], [21.0, 4.0], [21.0, 20.0], [3.0, 20.0]]), Line(&[[10.0, 4.0], [10.0, 20.0]]), Line(&[[6.0, 8.0], [7.0, 8.0]]), Line(&[[6.0, 12.0], [7.0, 12.0]])];
/// A half filled circle, for light and dark.
pub(crate) const MODE: Glyph = &[Circle([12.0, 12.0], 9.0), Line(&[[12.0, 3.0], [12.0, 21.0]]), Line(&[[15.0, 5.0], [15.0, 19.0]]), Line(&[[18.0, 7.0], [18.0, 17.0]])];
pub(crate) const DOWN: Glyph = &[Line(&[[6.0, 9.0], [12.0, 15.0], [18.0, 9.0]])];
pub(crate) const RIGHT: Glyph = &[Line(&[[9.0, 6.0], [15.0, 12.0], [9.0, 18.0]])];
/// An arrow going round.
pub(crate) const REFRESH: Glyph = &[Curve([12.25, 12.4], 8.1, 34.0, 343.0), Line(&[[20.0, 4.0], [20.0, 10.0], [14.0, 10.0]])];
pub(crate) const CLIPS: Glyph = &[
    Loop(&[[3.0, 5.0], [21.0, 5.0], [21.0, 19.0], [3.0, 19.0]]),
    Line(&[[7.0, 5.0], [7.0, 19.0]]),
    Line(&[[17.0, 5.0], [17.0, 19.0]]),
    Line(&[[3.0, 10.0], [7.0, 10.0]]),
    Line(&[[17.0, 10.0], [21.0, 10.0]]),
    Line(&[[3.0, 14.0], [7.0, 14.0]]),
    Line(&[[17.0, 14.0], [21.0, 14.0]]),
];
pub(crate) const STAR: Glyph = &[Loop(&[[12.0, 2.0], [15.1, 8.4], [22.1, 9.4], [17.1, 14.3], [18.3, 21.3], [12.0, 17.9], [5.7, 21.3], [6.9, 14.3], [1.9, 9.4], [8.9, 8.4]])];
pub(crate) const GENERAL: Glyph = &[
    Line(&[[3.0, 7.0], [8.0, 7.0]]),
    Line(&[[12.0, 7.0], [21.0, 7.0]]),
    Line(&[[3.0, 17.0], [13.0, 17.0]]),
    Line(&[[17.0, 17.0], [21.0, 17.0]]),
    Loop(&[[8.0, 5.0], [12.0, 5.0], [12.0, 9.0], [8.0, 9.0]]),
    Loop(&[[13.0, 15.0], [17.0, 15.0], [17.0, 19.0], [13.0, 19.0]]),
];
pub(crate) const KEYS: Glyph = &[
    Loop(&[[2.0, 5.0], [22.0, 5.0], [22.0, 19.0], [2.0, 19.0]]),
    Dot([6.0, 9.0]),
    Dot([10.0, 9.0]),
    Dot([14.0, 9.0]),
    Dot([18.0, 9.0]),
    Dot([6.0, 12.0]),
    Dot([10.0, 12.0]),
    Dot([14.0, 12.0]),
    Dot([18.0, 12.0]),
    Line(&[[8.0, 15.0], [16.0, 15.0]]),
];
pub(crate) const VIDEO: Glyph = &[Loop(&[[3.0, 6.0], [15.0, 6.0], [15.0, 18.0], [3.0, 18.0]]), Line(&[[15.0, 10.0], [21.0, 7.0], [21.0, 17.0], [15.0, 14.0]])];
pub(crate) const AUDIO: Glyph = &[Loop(&[[3.0, 9.0], [7.0, 9.0], [12.0, 4.0], [12.0, 20.0], [7.0, 15.0], [3.0, 15.0]]), Curve([13.0, 12.0], 5.0, -53.0, 53.0), Curve([13.75, 12.0], 8.75, -53.0, 53.0)];
pub(crate) const HELP: Glyph = &[Circle([12.0, 12.0], 10.0), Curve([12.0, 9.2], 3.0, 183.0, 430.0), Line(&[[13.0, 12.0], [12.2, 12.7], [12.0, 14.0]]), Dot([12.0, 17.0])];
pub(crate) const NEWS: Glyph = &[Loop(&[[4.0, 3.0], [20.0, 3.0], [20.0, 21.0], [4.0, 21.0]]), Line(&[[8.0, 8.0], [16.0, 8.0]]), Line(&[[8.0, 12.0], [16.0, 12.0]]), Line(&[[8.0, 16.0], [12.0, 16.0]])];
pub(crate) const FEEDBACK: Glyph = &[Loop(&[[3.0, 4.0], [21.0, 4.0], [21.0, 17.0], [9.0, 17.0], [3.0, 21.0]]), Line(&[[8.0, 10.0], [16.0, 10.0]])];
/// The star filled: its points, then its middle.
pub(crate) const STAR_FILLED: Glyph = &[
    Fill(&[[12.0, 2.0], [15.1, 8.4], [8.9, 8.4]]),
    Fill(&[[22.1, 9.4], [17.1, 14.3], [15.1, 8.4]]),
    Fill(&[[18.3, 21.3], [12.0, 17.9], [17.1, 14.3]]),
    Fill(&[[5.7, 21.3], [6.9, 14.3], [12.0, 17.9]]),
    Fill(&[[1.9, 9.4], [8.9, 8.4], [6.9, 14.3]]),
    Fill(&[[8.9, 8.4], [15.1, 8.4], [17.1, 14.3], [12.0, 17.9], [6.9, 14.3]]),
];
pub(crate) const SEARCH: Glyph = &[Circle([10.0, 10.0], 7.0), Line(&[[15.0, 15.0], [21.0, 21.0]])];
pub(crate) const SORT: Glyph = &[Line(&[[3.0, 6.0], [15.0, 6.0]]), Line(&[[3.0, 11.0], [12.0, 11.0]]), Line(&[[3.0, 16.0], [9.0, 16.0]]), Line(&[[18.0, 9.0], [18.0, 20.0]]), Line(&[[15.0, 17.0], [18.0, 20.0], [21.0, 17.0]])];
pub(crate) const MONTAGE: Glyph = &[
    Loop(&[[3.0, 7.0], [20.0, 3.0], [21.0, 7.0], [4.0, 11.0]]),
    Loop(&[[4.0, 11.0], [21.0, 11.0], [21.0, 21.0], [4.0, 21.0]]),
    Line(&[[8.0, 7.0], [11.0, 9.0]]),
    Line(&[[14.0, 5.0], [17.0, 7.0]]),
];
pub(crate) const MORE: Glyph = &[Dot([5.0, 12.0]), Dot([12.0, 12.0]), Dot([19.0, 12.0])];
pub(crate) const CLOSE: Glyph = &[Line(&[[6.0, 6.0], [18.0, 18.0]]), Line(&[[18.0, 6.0], [6.0, 18.0]])];
pub(crate) const BACK: Glyph = &[Line(&[[15.0, 5.0], [8.0, 12.0], [15.0, 19.0]])];
pub(crate) const PLAY: Glyph = &[Fill(&[[6.0, 4.0], [20.0, 12.0], [6.0, 20.0]])];
pub(crate) const PAUSE: Glyph = &[Fill(&[[7.0, 5.0], [10.0, 5.0], [10.0, 19.0], [7.0, 19.0]]), Fill(&[[14.0, 5.0], [17.0, 5.0], [17.0, 19.0], [14.0, 19.0]])];
pub(crate) const ADD: Glyph = &[Line(&[[5.0, 12.0], [19.0, 12.0]]), Line(&[[12.0, 5.0], [12.0, 19.0]])];
/// Scissors.
pub(crate) const CUT: Glyph = &[Circle([6.0, 7.0], 3.0), Circle([6.0, 17.0], 3.0), Line(&[[8.0, 9.0], [11.0, 12.0], [20.0, 21.0]]), Line(&[[8.0, 15.0], [11.0, 12.0], [20.0, 3.0]])];
pub(crate) const SHARE: Glyph = &[Line(&[[12.0, 14.0], [12.0, 3.0]]), Line(&[[8.0, 7.0], [12.0, 3.0], [16.0, 7.0]]), Line(&[[6.0, 10.0], [4.0, 10.0], [4.0, 21.0], [20.0, 21.0], [20.0, 10.0], [18.0, 10.0]])];
pub(crate) const FOLDER: Glyph = &[Loop(&[[2.0, 4.0], [9.0, 4.0], [12.0, 7.0], [22.0, 7.0], [22.0, 20.0], [2.0, 20.0]])];

/// Paints `glyph` in a square `size` wide around `center`.
pub(crate) fn paint(painter: &egui::Painter, center: egui::Pos2, size: f32, glyph: Glyph, color: Color32) {
    let k = size / 24.0;
    let at = |[x, y]: [f32; 2]| center + egui::vec2(x - 12.0, y - 12.0) * k;
    let line = egui::Stroke::new(1.75 * k, color);
    for part in glyph {
        painter.add(match *part {
            Line(points) => egui::Shape::line(points.iter().map(|&p| at(p)).collect(), line),
            Loop(points) => egui::Shape::closed_line(points.iter().map(|&p| at(p)).collect(), line),
            Circle(middle, r) => egui::Shape::circle_stroke(at(middle), r * k, line),
            Curve([x, y], r, from, to) => {
                let point = |i: u8| (from + (to - from) * i as f32 / 16.0).to_radians().sin_cos();
                egui::Shape::line((0..=16).map(point).map(|(sin, cos)| at([x + r * cos, y + r * sin])).collect(), line)
            }
            Dot(middle) => egui::Shape::circle_filled(at(middle), 1.1 * k, color),
            // With a line around it, so shapes side by side leave no seam.
            Fill(points) => egui::Shape::convex_polygon(points.iter().map(|&p| at(p)).collect(), color, egui::Stroke::new(k, color)),
        });
    }
}

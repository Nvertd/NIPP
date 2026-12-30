//! The icons: lines 2 wide with round ends, on a grid of 24 by 24.

use std::collections::HashMap;
use std::sync::OnceLock;

use egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use kurbo::{BezPath, Circle, PathEl, RoundedRect, Shape as _};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Check,
    Cross,
    Bracket,
    Focus,
    Panorama,
    Scene,
    Horizontal,
    Vertical,
    Home,
    Swap,
    Down,
    Sort,
    Bin,
    Warning,
    Grip,
    Sun,
    Help,
    History,
    Grid,
    Photo,
    Find,
    Rules,
    Plus,
    Magnify,
    Stack,
    Tag,
    Filter,
    Star,
    Dots,
    Panel,
    Advance,
    Settings,
    Reset,
    Keyboard,
    Pencil,
    Folder,
    DeleteRejected,
    DeleteUnmarked,
    DeleteOthers,
    Number,
    Card,
    Dimensions,
    Calendar,
    Clock,
    Timer,
    Aperture,
    Compensation,
    Metering,
    Thermometer,
    Bolt,
    Camera,
    Lens,
    Focal,
    Stick,
    Files,
    Copy,
    Move,
    Export,
    Fit,
    Info,
    Jobs,
    Pause,
    Play,
    Stop,
    Lock,
    Shrink,
    Expand,
    Queue,
    File,
    Side,
    Next,
    DeleteJpeg,
    DeleteRaw,
    DeleteXmp,
    Arrow,
    Save,
    Right,
    Back,
    /// Two pictures side by side, and one with a line across.
    Both,
    Split,
    /// The two ends of a handle to drag.
    Ends,
    Tip,
}

const ALL: [Icon; 82] = [
    Icon::Check,
    Icon::Cross,
    Icon::Bracket,
    Icon::Focus,
    Icon::Panorama,
    Icon::Scene,
    Icon::Horizontal,
    Icon::Vertical,
    Icon::Home,
    Icon::Swap,
    Icon::Down,
    Icon::Sort,
    Icon::Bin,
    Icon::Warning,
    Icon::Grip,
    Icon::Sun,
    Icon::Help,
    Icon::History,
    Icon::Grid,
    Icon::Photo,
    Icon::Find,
    Icon::Rules,
    Icon::Plus,
    Icon::Magnify,
    Icon::Stack,
    Icon::Tag,
    Icon::Filter,
    Icon::Star,
    Icon::Dots,
    Icon::Panel,
    Icon::Advance,
    Icon::Settings,
    Icon::Reset,
    Icon::Keyboard,
    Icon::Pencil,
    Icon::Folder,
    Icon::DeleteRejected,
    Icon::DeleteUnmarked,
    Icon::DeleteOthers,
    Icon::Number,
    Icon::Card,
    Icon::Dimensions,
    Icon::Calendar,
    Icon::Clock,
    Icon::Timer,
    Icon::Aperture,
    Icon::Compensation,
    Icon::Metering,
    Icon::Thermometer,
    Icon::Bolt,
    Icon::Camera,
    Icon::Lens,
    Icon::Focal,
    Icon::Stick,
    Icon::Files,
    Icon::Copy,
    Icon::Move,
    Icon::Export,
    Icon::Fit,
    Icon::Info,
    Icon::Jobs,
    Icon::Pause,
    Icon::Play,
    Icon::Stop,
    Icon::Lock,
    Icon::Shrink,
    Icon::Expand,
    Icon::Queue,
    Icon::File,
    Icon::Side,
    Icon::Next,
    Icon::DeleteJpeg,
    Icon::DeleteRaw,
    Icon::DeleteXmp,
    Icon::Arrow,
    Icon::Save,
    Icon::Right,
    Icon::Back,
    Icon::Both,
    Icon::Split,
    Icon::Ends,
    Icon::Tip,
];

enum Part {
    /// Written as in SVG files.
    Path(&'static str),
    /// Left, top, width, height and corner radius.
    Rect(f64, f64, f64, f64, f64),
    /// Center and radius.
    Circle(f64, f64, f64),
}
use Part::{Circle as Round, Path, Rect as Box};

impl Icon {
    fn parts(self) -> &'static [Part] {
        match self {
            Icon::Check => &[Path("M5 13l4 4L19 7")],
            Icon::Cross => &[Path("M6 6l12 12M18 6L6 18")],
            Icon::Bracket => &[Box(3.0, 3.0, 18.0, 18.0, 4.0), Path("M12 7v6M9 10h6M9 16.5h6")],
            Icon::Focus => &[
                Path("M3 8V5a2 2 0 0 1 2-2h3M16 3h3a2 2 0 0 1 2 2v3M21 16v3a2 2 0 0 1-2 2h-3M8 21H5a2 2 0 0 1-2-2v-3"),
                Round(12.0, 12.0, 3.5),
            ],
            Icon::Panorama => &[Path("M2.5 6c6 2.5 13 2.5 19 0v12c-6-2.5-13-2.5-19 0zM9 7.7v8.6M15 7.7v8.6")],
            Icon::Scene => &[Box(3.0, 3.0, 8.0, 8.0, 2.0), Box(13.0, 3.0, 8.0, 8.0, 2.0), Path("M3 16h18M3 20.5h12")],
            Icon::Horizontal => &[Box(2.5, 6.0, 19.0, 12.0, 2.0)],
            Icon::Vertical => &[Box(6.0, 2.5, 12.0, 19.0, 2.0)],
            Icon::Home => &[Path("M4 11l8-7 8 7v8a1.5 1.5 0 0 1-1.5 1.5H15V14H9v6.5H5.5A1.5 1.5 0 0 1 4 19z")],
            Icon::Swap => &[Path("M4 8h14M14 4l4 4-4 4M20 16H6M10 12l-4 4 4 4")],
            Icon::Down => &[Path("M5 9l7 7 7-7")],
            Icon::Sort => &[Path("M7 5v14M3.5 15.5L7 19l3.5-3.5M13 6h8M13 12h6M13 18h4")],
            Icon::Bin => &[Path("M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5")],
            Icon::Warning => &[Path("M12 3.5L2.5 20h19zM12 10v4.5M12 17.3v.01")],
            Icon::Grip => &[Path("M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01")],
            Icon::Sun => &[
                Round(12.0, 12.0, 4.0),
                Path("M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.4 1.4M17.6 17.6L19 19M5 19l1.4-1.4M17.6 6.4L19 5"),
            ],
            Icon::Help => {
                &[Round(12.0, 12.0, 9.0), Path("M9.5 9.5a2.5 2.5 0 1 1 3.6 2.2c-.7.4-1.1.9-1.1 1.8M12 17v.01")]
            }
            Icon::History => &[Path("M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5M12 7v5l3.5 2")],
            Icon::Grid => &[
                Box(4.0, 4.0, 6.5, 6.5, 1.2),
                Box(13.5, 4.0, 6.5, 6.5, 1.2),
                Box(4.0, 13.5, 6.5, 6.5, 1.2),
                Box(13.5, 13.5, 6.5, 6.5, 1.2),
            ],
            Icon::Photo => {
                &[Box(3.0, 4.5, 18.0, 15.0, 2.0), Round(8.5, 9.5, 1.5), Path("M4 17l5-4.5 3.5 3L16.5 11l4.5 4.5")]
            }
            Icon::Find => &[Round(10.5, 10.5, 6.5), Path("M15.5 15.5L21 21")],
            Icon::Rules => &[Path("M3 5h18M6.5 12h11M10 19h4")],
            Icon::Plus => &[Path("M12 5v14M5 12h14")],
            Icon::Magnify => &[Round(10.5, 10.5, 6.5), Path("M15.5 15.5L21 21M10.5 7.8v5.4M7.8 10.5h5.4")],
            Icon::Stack => &[Box(3.0, 9.0, 13.0, 11.0, 2.0), Path("M7 5.5h11a2 2 0 0 1 2 2V16")],
            Icon::Tag => &[
                Path("M3 11V4a1 1 0 0 1 1-1h7l9.5 9.5a1.5 1.5 0 0 1 0 2L14 21a1.5 1.5 0 0 1-2 0z"),
                Round(7.5, 7.5, 1.0),
            ],
            Icon::Filter => &[Path("M4 5h16l-6 7.5V19l-4-2v-4.5z")],
            Icon::Star => &[Path("M12 3.5l2.6 5.4 5.9.8-4.3 4.1 1 5.9L12 16.9l-5.2 2.8 1-5.9L3.5 9.7l5.9-.8z")],
            Icon::Dots => &[Path("M5 12h.01M12 12h.01M19 12h.01")],
            Icon::Panel => &[Box(3.0, 4.5, 18.0, 15.0, 2.0), Path("M9 4.5v15M16.5 9.5L14 12l2.5 2.5")],
            Icon::Advance => &[Path("M5 5l9 7-9 7zM19 5v14")],
            Icon::Settings => &[Path("M4 7h9M19 7h1M4 17h1M11 17h9"), Round(16.0, 7.0, 2.7), Round(8.0, 17.0, 2.7)],
            Icon::Keyboard => {
                &[Box(2.5, 6.0, 19.0, 12.0, 2.0), Path("M6.5 10h.01M10.2 10h.01M13.8 10h.01M17.5 10h.01M8 14h8")]
            }
            Icon::Pencil => &[Path(
                "M4 20l1.2-5L16.5 3.700a1.800 1.800 0 0 1 2.600 0l1.200 1.200a1.800 1.800 0 0 1 0 2.600L9 18.800zM14 6.200l3.800 3.80",
            )],
            Icon::Folder => &[Path("M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z")],
            Icon::DeleteRejected => &[Box(2.5, 4.0, 19.0, 16.0, 2.5), Path("M8.5 8.5l7 7M15.5 8.5l-7 7")],
            Icon::DeleteUnmarked => &[Path(
                "M2.5 9V6.5A2.5 2.5 0 0 1 5 4h1.500M10 4h4M17.500 4H19a2.5 2.5 0 0 1 2.5 2.5V9M21.500 11v2M21.500 15v2.500a2.5 \
                 2.5 0 0 1-2.5 2.5h-1.500M14 20h-4M6.500 20H5a2.500 2.500 0 0 1-2.500-2.500V15M2.500 13v-2",
            )],
            Icon::DeleteOthers => &[Path(
                "M18.5 4.1a2.5 2.5 0 0 1 3 2.4v11a2.5 2.5 0 0 1-2.5 2.5H8M4.5 19.900a2.5 2.5 0 0 1-2-2.4v-11A2.5 2.5 0 0 1 \
                 5 4h10.5M8 12.5l2.8 2.8 5.2-6M20.5 1.5l-17 21",
            )],
            Icon::Number => &[Path("M9.5 4l-2 16M16.5 4l-2 16M4.500 9h16M3.500 15h16")],
            Icon::Card => &[Path(
                "M7 3h8l4 4v12a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM9 6.5v3.500M12.200 6.5v3.500M15.400 8v2",
            )],
            Icon::Dimensions => &[Path("M4 10V4h6M20 14v6h-6M4 4l6.500 6.500M20 20l-6.500-6.500")],
            Icon::Calendar => &[Box(3.5, 5.0, 17.0, 15.5, 2.5), Path("M3.500 10h17M8 2.800v4M16 2.800v4")],
            Icon::Clock => &[Round(12.0, 12.0, 9.0), Path("M12 7v5l3.500 2")],
            Icon::Timer => &[Round(12.0, 13.5, 7.7), Path("M12 9.500v4M9.500 2.500h5M12 2.500v3")],
            // a cursive f, as in f-number
            Icon::Aperture => &[Path(
                "M19 4.800C18.200 2.600 15 2.300 13.600 4.900c-0.900 1.700-1.300 3.900-1.800 6.300l-1.300 6.100c-0.500 2.300-1.300 4.100-2.900 \
                 4.500-1.300 0.300-2.400-0.300-2.800-1.400M7.800 10h8.600",
            )],
            Icon::Compensation => &[Round(12.0, 12.0, 9.0), Path("M12 7v5.500M9.250 9.750h5.500M9.250 16h5.500")],
            Icon::Metering => &[Box(2.5, 5.0, 19.0, 14.0, 2.0), Round(12.0, 12.0, 3.0)],
            Icon::Thermometer => &[Path("M14.500 14V5.300a2.500 2.500 0 0 0-5 0V14a4.300 4.300 0 1 0 5 0zM12 9v8")],
            Icon::Bolt => &[Path("M13 2.500L5 13.500h6l-1 8 8-11h-6z")],
            Icon::Camera => &[
                Path(
                    "M4 7.500h3.200L9 5h6l1.800 2.500H20A1.500 1.500 0 0 1 21.500 9v9a1.500 1.500 0 0 1-1.500 1.500H4A1.500 1.500 0 0 1 2.500 \
                     18V9A1.500 1.500 0 0 1 4 7.500z",
                ),
                Round(12.0, 13.2, 3.6),
            ],
            Icon::Lens => &[Path("M22.5 8.5H20V7h-9.5l-2-1.5h-7v13h7l2-1.5H20v-1.500h2.500zM16 7v10M8.500 5.500v13")],
            Icon::Stick => &[Box(7.0, 9.0, 10.0, 12.0, 2.0), Path("M9 9V3.500h6V9M11 6h.01M13 6h.01")],
            Icon::Files => &[Path(
                "M3 17V6a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2M3 17a2 2 0 0 0 2 2h4M13 15.500h8M18 12l3.500 3.500L18 19",
            )],
            Icon::Copy => &[
                Box(8.5, 8.5, 12.0, 12.0, 2.0),
                Path(
                    "M15.5 5V4.500a1.500 1.500 0 0 0-1.500-1.500H4.500A1.500 1.500 0 0 0 3 4.500V14a1.500 1.500 0 0 0 1.500 1.500H5",
                ),
            ],
            Icon::Move => &[Path(
                "M3 18V6a2 2 0 0 1 2-2h4l2 2.500h8a2 2 0 0 1 2 2V18a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM8 13h7.500M12.500 10l3 3-3 3",
            )],
            Icon::Jobs => &[Path("M4 6l1.500 1.500L8 5M4 12.500l1.500 1.500L8 11.500M12 6.500h8M12 13h8M4 19h16")],
            Icon::Pause => &[Path("M9 7v10M15 7v10")],
            Icon::Play => &[Path("M8.500 6.500l9 5.500-9 5.500z")],
            Icon::Stop => &[Box(8.0, 8.0, 8.0, 8.0, 1.0), Path("M9.500 11h5M9.500 13h5")],
            Icon::Lock => &[Box(5.0, 11.0, 14.0, 9.5, 2.0), Path("M8 11V7.500a4 4 0 0 1 8 0V11")],
            Icon::Shrink => &[Path("M20 4l-6.500 6.500M13.500 5v5.500H19M4 20l6.500-6.500M10.500 19v-5.500H5")],
            Icon::Expand => &[Path("M13.500 10.500L20 4M14.500 4H20v5.500M10.500 13.500L4 20M9.500 20H4v-5.500")],
            Icon::Queue => &[Path("M4 6h16M4 12h16M4 18h16")],
            Icon::File => &[Path("M6 21a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h8l6 6v10a2 2 0 0 1-2 2zM14 3v6h6")],
            Icon::Side => &[Box(3.0, 4.5, 18.0, 15.0, 2.0), Path("M9.500 4.500v15")],
            Icon::Next => &[Path("M12 19V6M6.500 11.500L12 6l5.500 5.500M5 3h14")],
            Icon::DeleteJpeg => &[Box(2.5, 3.0, 13.0, 10.0, 2.0), Path("M8.500 17v2a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2v-6a2 2 0 0 0-2-2h-.5M6.500 5.800l5 4.400M11.500 5.800l-5 4.400")],
            Icon::DeleteRaw => &[Path("M5 13a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v2M12.500 13.800l5 4.400M17.500 13.800l-5 4.400"), Box(8.5, 11.0, 13.0, 10.0, 2.0)],
            Icon::DeleteXmp => &[Path("M6 21a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h8l6 6v10a2 2 0 0 1-2 2zM14 3v6h6M9.500 12.500l5 5M14.500 12.500l-5 5")],
            Icon::Arrow => &[Path("M4 12h15M13 6l6 6-6 6")],
            Icon::Save => &[Path("M5 3.500h11.500l4 4V19a1.500 1.500 0 0 1-1.500 1.500H5A1.500 1.500 0 0 1 3.500 19V5A1.500 1.500 0 0 1 5 3.500zM8 3.500V9h7V3.500M7 20.500V14h10v6.500")],
            Icon::Right => &[Path("M9 6l6 6-6 6")],
            Icon::Back => &[Path("M19 12H5M11 6l-6 6 6 6")],
            Icon::Export => &[Path("M12 15V3M7.500 7.500L12 3l4.500 4.500M4 14v5a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5")],
            Icon::Both => &[Box(3.0, 5.0, 7.5, 14.0, 1.5), Box(13.5, 5.0, 7.5, 14.0, 1.5)],
            Icon::Split => &[
                Box(3.0, 5.0, 18.0, 14.0, 2.0),
                Path("M12 2.5v19M8.5 10L6.5 12l2 2M15.5 10l2 2-2 2"),
            ],
            Icon::Ends => &[Path("M9 7l-5 5 5 5M15 7l5 5-5 5")],
            Icon::Tip => &[Path(
                "M9 17.5h6M10 21h4M12 3a6.2 6.2 0 0 0-3.6 11.2c.4.3.6.8.6 1.3v2h6v-2c0-.5.2-1 .6-1.3A6.2 6.2 0 0 0 12 3z",
            )],
            Icon::Fit => &[
                Box(3.0, 4.5, 18.0, 15.0, 2.0),
                Box(6.5, 8.0, 4.5, 3.5, 0.0),
                Box(13.0, 8.0, 4.5, 3.5, 0.0),
                Path("M6.5 15.500h11"),
            ],
            Icon::Info => &[Round(12.0, 12.0, 9.0), Path("M12 11v5.500M12 7.600v.01")],
            Icon::Focal => &[Path("M3 5v14M21 5v14M6.500 12h11M9.500 9l-3 3 3 3M14.500 9l3 3-3 3")],
            Icon::Reset => &[Path("M9 5L4.5 9.5 9 14M4.5 9.5H14a5 5 0 0 1 0 10H8.5")],
        }
    }

    /// The icon as lines on the 24 by 24 grid.
    fn lines(self) -> &'static [Vec<Pos2>] {
        static LINES: OnceLock<HashMap<Icon, Vec<Vec<Pos2>>>> = OnceLock::new();
        &LINES.get_or_init(|| ALL.into_iter().map(|icon| (icon, flatten(icon.parts()))).collect())[&self]
    }

    /// Draws the icon as large as `rect`, with lines of `width` on its grid.
    pub fn paint_lines(self, painter: &Painter, rect: Rect, color: Color32, width: f32) {
        let unit = rect.width() / 24.0;
        let stroke = Stroke::new(width * unit, color);
        for line in self.lines() {
            let points: Vec<Pos2> = line.iter().map(|p| rect.min + p.to_vec2() * unit).collect();
            // round ends
            for end in [points[0], points[points.len() - 1]] {
                painter.circle_filled(end, stroke.width / 2.0, color);
            }
            painter.line(points, stroke);
        }
    }

    pub fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        self.paint_lines(painter, rect, color, if matches!(self, Icon::Dots | Icon::Grip) { 3.0 } else { 2.0 });
    }

    /// Mirrored left to right.
    pub fn paint_mirrored(self, painter: &Painter, rect: Rect, color: Color32) {
        let unit = rect.width() / 24.0;
        for line in self.lines() {
            let points = line.iter().map(|p| pos2(rect.right() - p.x * unit, rect.top() + p.y * unit)).collect();
            painter.line(points, Stroke::new(2.0 * unit, color));
        }
    }
}

/// A filled star.
pub fn paint_star(painter: &Painter, rect: Rect, color: Color32) {
    let unit = rect.width() / 24.0;
    let edge: Vec<Pos2> = Icon::Star.lines()[0].iter().map(|p| rect.min + p.to_vec2() * unit).collect();
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.min + vec2(12.0, 12.0) * unit, color);
    for point in &edge {
        mesh.colored_vertex(*point, color);
    }
    for i in 1..edge.len() as u32 {
        mesh.add_triangle(0, i, i + 1);
    }
    painter.add(Shape::mesh(mesh));
    painter.line(edge, Stroke::new(1.5 * unit, color)); // smooths the edge
}

fn flatten(parts: &[Part]) -> Vec<Vec<Pos2>> {
    let mut lines: Vec<Vec<Pos2>> = Vec::new();
    for part in parts {
        let path = match *part {
            Path(text) => BezPath::from_svg(text).expect("icons are valid"),
            Box(x, y, w, h, r) => RoundedRect::new(x, y, x + w, y + h, r).to_path(0.05),
            Round(x, y, r) => Circle::new((x, y), r).to_path(0.05),
        };
        kurbo::flatten(path, 0.05, |step| {
            let point = |p: kurbo::Point| pos2(p.x as f32, p.y as f32);
            match step {
                PathEl::MoveTo(p) => lines.push(vec![point(p)]),
                PathEl::LineTo(p) => lines.last_mut().expect("lines start with a move").push(point(p)),
                PathEl::ClosePath => {
                    let line = lines.last_mut().expect("lines start with a move");
                    line.push(line[0]);
                }
                _ => {}
            }
        });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_stay_on_their_grid() {
        for icon in ALL {
            for line in icon.lines() {
                assert!(line.len() > 1, "{icon:?}");
                assert!(line.iter().all(|p| (1.0..=23.0).contains(&p.x) && (1.0..=23.0).contains(&p.y)), "{icon:?}");
            }
        }
    }
}

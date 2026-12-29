use std::f32::consts::{PI, TAU};
use std::iter::Peekable;
use std::str::Chars;

use crate::geometry::{Area, Point};

const CURVE_STEPS: usize = 16;
const ARC_STEP: f32 = PI / 16.0;
const ICON_SIDE: f32 = 24.0;
const RING_SIDE: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Frame,
    Window,
    Screen,
    AllScreens,
    Scroll,
    Gear,
    Film,
    Move,
    Arrow,
    Line,
    Pencil,
    Marker,
    Rectangle,
    Oval,
    Text,
    Number,
    Blur,
    Undo,
    Copy,
    Save,
    Print,
    Close,
    Down,
    Check,
    Picture,
    Video,
    Again,
    Pause,
    Play,
    Trash,
}

impl Icon {
    const fn path(self) -> &'static str {
        match self {
            Self::Frame => "M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4",
            Self::Window => "M3 5h18v14H3zM3 9h18",
            Self::Screen => "M3 4h18v12H3zM9 20h6M12 16v4",
            Self::AllScreens => "M2 6h9v8H2zM13 6h9v8h-9zM6 18h12",
            Self::Scroll => "M6 3h12v18H6zM12 8v8M9 13l3 3 3-3",
            Self::Gear => {
                "M12 8a4 4 0 1 0 .01 0M12 2v3M12 19v3M2 12h3M19 12h3M5 5l2 2M17 17l2 2M19 5l-2 2M7 17l-2 2"
            }
            Self::Film => "M4 4h16v16H4zM8 4v16M16 4v16M4 9h4M4 15h4M16 9h4M16 15h4",
            Self::Move => "M12 3v18M3 12h18M9 6l3-3 3 3M9 18l3 3 3-3M6 9l-3 3 3 3M18 9l3 3-3 3",
            Self::Arrow => "M5 19 19 5M10 5h9v9",
            Self::Line => "M5 19 19 5",
            Self::Pencil => "M4 20l1-5L16 4l4 4L9 19z",
            Self::Marker => "M8 14 16 4l4 3-8 10zM8 14l4 3-3 3H4z",
            Self::Rectangle => "M4 6h16v12H4z",
            Self::Oval => "M12 6c5 0 9 2.7 9 6s-4 6-9 6-9-2.7-9-6 4-6 9-6z",
            Self::Text => "M5 6V4h14v2M12 4v16M9 20h6",
            Self::Number => "M12 3a9 9 0 1 0 .01 0M10 9l2-1.5V16",
            Self::Blur => "M12 3c4 5 6 8 6 11a6 6 0 0 1-12 0c0-3 2-6 6-11zM9 14a3 3 0 0 0 3 3",
            Self::Undo => "M8 5 4 9l4 4M4 9h10a5 5 0 0 1 0 10H9",
            Self::Copy => "M8 8h12v12H8zM16 8V4H4v12h4",
            Self::Save => "M12 3v12M7 10l5 5 5-5M4 20h16",
            Self::Print => "M7 8V3h10v5M4 8h16v9h-3M7 17H4V8M7 14h10v7H7z",
            Self::Close => "M6 6l12 12M18 6 6 18",
            Self::Down => "M6 9l6 6 6-6",
            Self::Check => "M5 12l5 5 9-10",
            Self::Picture => "M3 5h18v14H3zM3 16l5-5 4 4 3-3 6 5M16 9h.01",
            Self::Video => "M3 6h12v12H3zM15 10l6-3v10l-6-3",
            Self::Again => "M19 12a7 7 0 1 1-2-5M19 3v5h-5",
            Self::Pause => "M8 5v14M16 5v14",
            Self::Play => "M8 5l11 7-11 7z",
            Self::Trash => "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13",
        }
    }

    pub fn lines(self, area: &Area) -> Vec<Vec<Point>> {
        stretch(flatten(self.path()), ICON_SIDE, area)
    }
}

pub fn ring(area: &Area) -> Vec<Vec<Point>> {
    let path = "M70 9C38 -1 7 17 6 50S30 96 56 94 96 72 93 44 66 5 36 11";
    stretch(flatten(path), RING_SIDE, area)
}

fn stretch(mut lines: Vec<Vec<Point>>, side: f32, area: &Area) -> Vec<Vec<Point>> {
    let whole = Area::sized(0.0, 0.0, side, side);
    for point in lines.iter_mut().flatten() {
        *point = point.carried(&whole, area);
    }
    lines
}

fn flatten(path: &str) -> Vec<Vec<Point>> {
    let mut reader = Reader(path.chars().peekable());
    let mut pen = Pen::default();
    let mut command = 'M';
    while let Some(next) = reader.next_symbol() {
        if next.is_ascii_alphabetic() {
            command = next;
            reader.0.next();
        }
        pen.apply(command, &mut reader);
        if command == 'M' {
            command = 'L';
        }
    }
    pen.lines
}

struct Reader<'a>(Peekable<Chars<'a>>);

impl Reader<'_> {
    fn next_symbol(&mut self) -> Option<char> {
        while self.0.next_if_eq(&' ').is_some() {}
        self.0.peek().copied()
    }

    fn number(&mut self) -> f32 {
        self.next_symbol();
        let mut text = String::new();
        text.extend(self.0.next_if_eq(&'-'));
        while let Some(symbol) = self
            .0
            .next_if(|symbol| symbol.is_ascii_digit() || *symbol == '.')
        {
            text.push(symbol);
        }
        text.parse().unwrap_or_default()
    }

    fn point(&mut self, origin: Point) -> Point {
        let x = self.number();
        origin.offset(x, self.number())
    }
}

#[derive(Default)]
struct Pen {
    lines: Vec<Vec<Point>>,
    position: Point,
    start: Point,
    last_control: Option<Point>,
}

impl Pen {
    fn apply(&mut self, command: char, reader: &mut Reader<'_>) {
        let origin = if command.is_ascii_lowercase() {
            self.position
        } else {
            Point::default()
        };
        let previous_control = self.last_control.take();
        match command.to_ascii_uppercase() {
            'M' => {
                self.position = reader.point(origin);
                self.start = self.position;
                self.lines.push(vec![self.position]);
            }
            'L' => self.line_to(reader.point(origin)),
            'H' => {
                let x = origin.x + reader.number();
                self.line_to(Point::new(x, self.position.y));
            }
            'V' => {
                let y = origin.y + reader.number();
                self.line_to(Point::new(self.position.x, y));
            }
            'C' => {
                let first = reader.point(origin);
                let second = reader.point(origin);
                self.curve_to(first, second, reader.point(origin));
            }
            'S' => {
                let first = previous_control.map_or(self.position, |control| {
                    self.position + (self.position - control)
                });
                let second = reader.point(origin);
                self.curve_to(first, second, reader.point(origin));
            }
            'A' => {
                let radius = reader.number();
                reader.number();
                reader.number();
                let is_large = reader.number() > 0.0;
                let is_clockwise = reader.number() > 0.0;
                self.arc_to(radius, is_large, is_clockwise, reader.point(origin));
            }
            _ => self.line_to(self.start),
        }
    }

    fn line_to(&mut self, point: Point) {
        if let Some(line) = self.lines.last_mut() {
            line.push(point);
        }
        self.position = point;
    }

    fn curve_to(&mut self, first: Point, second: Point, end: Point) {
        let start = self.position;
        for step in 1..=CURVE_STEPS {
            let time = step as f32 / CURVE_STEPS as f32;
            let rest = 1.0 - time;
            let weights = [
                rest.powi(3),
                3.0 * rest * rest * time,
                3.0 * rest * time * time,
                time.powi(3),
            ];
            let points = [start, first, second, end];
            let mix = |value: fn(&Point) -> f32| {
                points
                    .iter()
                    .zip(weights)
                    .map(|(point, weight)| value(point) * weight)
                    .sum()
            };
            self.line_to(Point::new(mix(|point| point.x), mix(|point| point.y)));
        }
        self.last_control = Some(second);
    }

    fn arc_to(&mut self, radius: f32, is_large: bool, is_clockwise: bool, end: Point) {
        let start = self.position;
        let half = start.distance(end) / 2.0;
        let radius = radius.max(half);
        let height = (radius * radius - half * half).sqrt();
        let side = if is_large == is_clockwise { -1.0 } else { 1.0 };
        let middle = Area::around(start, end).center();
        let center = Point::new(
            middle.x - side * height * (end.y - start.y) / (half * 2.0),
            middle.y + side * height * (end.x - start.x) / (half * 2.0),
        );
        let first = (start.y - center.y).atan2(start.x - center.x);
        let last = (end.y - center.y).atan2(end.x - center.x);
        let sweep = if is_clockwise {
            (last - first).rem_euclid(TAU)
        } else {
            -(first - last).rem_euclid(TAU)
        };
        let steps = (sweep.abs() / ARC_STEP).ceil();
        for step in 1..steps as usize {
            let angle = first + sweep * step as f32 / steps;
            self.line_to(center.offset(radius * angle.cos(), radius * angle.sin()));
        }
        self.line_to(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extent(path: &str) -> Area {
        Area::spanning(&flatten(path).concat())
    }

    #[test]
    fn lines_follow_repeated_and_relative_commands() {
        let lines = flatten("M5 19 19 5M10 5h9v9");
        assert_eq!(lines[0], [Point::new(5.0, 19.0), Point::new(19.0, 5.0)]);
        assert_eq!(lines[1].last(), Some(&Point::new(19.0, 14.0)));
    }

    #[test]
    fn almost_closed_arc_draws_a_full_circle() {
        let circle = extent("M12 3a9 9 0 1 0 .01 0");
        for (actual, expected) in [
            (circle.left, 3.0),
            (circle.top, 3.0),
            (circle.right, 21.0),
            (circle.bottom, 21.0),
        ] {
            assert!((actual - expected).abs() < 0.1, "{circle:?}");
        }
    }

    #[test]
    fn half_circles_bend_to_the_right_side() {
        let drop = extent("M18 14a6 6 0 0 1-12 0");
        assert!((drop.bottom - 20.0).abs() < 0.1, "{drop:?}");
        let undo = extent("M14 9a5 5 0 0 1 0 10");
        assert!((undo.right - 19.0).abs() < 0.1, "{undo:?}");
    }
}

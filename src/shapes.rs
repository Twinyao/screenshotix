use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::geometry::{Area, Edges, Point};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pen {
    pub color: Color,
    pub thickness: f32,
}

impl Default for Pen {
    fn default() -> Self {
        Self {
            color: Color::RED,
            thickness: 4.0,
        }
    }
}

impl Pen {
    pub const THINNEST: f32 = 1.0;
    pub const THICKEST: f32 = 50.0;
    pub const RANGE: f32 = Self::THICKEST - Self::THINNEST;

    pub fn line_width(&self, is_marker: bool) -> f32 {
        if is_marker {
            self.thickness * 4.0
        } else {
            self.thickness
        }
    }

    pub fn font_size(&self) -> f32 {
        10.0 + 2.0 * self.thickness
    }

    pub fn number_radius(&self) -> f32 {
        9.0 + self.thickness
    }

    fn head_length(&self) -> f32 {
        8.0 + 3.0 * self.thickness
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Arrow,
    Line,
    Rectangle,
    Oval,
    Blur,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    From,
    To,
    Sides(Edges),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Stretched {
        form: Form,
        from: Point,
        to: Point,
        pen: Pen,
    },
    Freehand {
        is_marker: bool,
        points: Vec<Point>,
        pen: Pen,
    },
    Text {
        at: Point,
        text: String,
        pen: Pen,
        size: Point,
    },
    Number {
        at: Point,
        value: usize,
        pen: Pen,
    },
}

pub const GRIP_MARGIN: f32 = 5.0;
const SHORTEST_SIDE_WITH_GRIP: f32 = 36.0;
const HEAD_ANGLE: f32 = 0.55;
const SMALLEST: f32 = 3.0;

impl Shape {
    pub fn is_visible(&self, unit: f32) -> bool {
        match self {
            Self::Stretched { from, to, .. } => from.distance(*to) >= SMALLEST * unit,
            Self::Text { text, .. } => !text.trim().is_empty(),
            Self::Freehand { .. } | Self::Number { .. } => true,
        }
    }

    pub fn is_dot(&self, unit: f32) -> bool {
        match self {
            Self::Freehand { .. } => {
                let area = self.area();
                area.width().max(area.height()) < SMALLEST * unit
            }
            Self::Number { .. } => true,
            Self::Stretched { .. } | Self::Text { .. } => false,
        }
    }

    pub fn stretch_to(&mut self, point: Point) {
        match self {
            Self::Stretched { to, .. } => *to = point,
            Self::Freehand { points, .. } => points.push(point),
            Self::Text { at, .. } | Self::Number { at, .. } => *at = point,
        }
    }

    pub const fn is_blur(&self) -> bool {
        matches!(
            self,
            Self::Stretched {
                form: Form::Blur,
                ..
            }
        )
    }

    pub const fn has_two_ends(&self) -> bool {
        matches!(
            self,
            Self::Stretched {
                form: Form::Arrow | Form::Line,
                ..
            }
        )
    }

    pub const fn pen(&self) -> Pen {
        match self {
            Self::Stretched { pen, .. }
            | Self::Freehand { pen, .. }
            | Self::Text { pen, .. }
            | Self::Number { pen, .. } => *pen,
        }
    }

    pub const fn take_pen(&mut self, new: Pen) {
        if self.is_blur() {
            return;
        }
        match self {
            Self::Stretched { pen, .. }
            | Self::Freehand { pen, .. }
            | Self::Text { pen, .. }
            | Self::Number { pen, .. } => *pen = new,
        }
    }

    pub fn area(&self) -> Area {
        match self {
            Self::Stretched { from, to, .. } => Area::around(*from, *to),
            Self::Freehand { points, .. } => Area::spanning(points),
            Self::Text { at, size, .. } => Area::sized(at.x, at.y, size.x, size.y),
            Self::Number { at, pen, .. } => Area::centered(*at, pen.number_radius()),
        }
    }

    pub fn is_touched(&self, point: Point, reach: f32) -> bool {
        let area = self.area();
        match self {
            Self::Stretched {
                form,
                from,
                to,
                pen,
            } => {
                let reach = pen.thickness / 2.0 + reach;
                match form {
                    Form::Line => is_near_path(&[*from, *to], point, reach),
                    Form::Arrow => {
                        is_near_path(&[*from, *to], point, reach)
                            || is_near_path(&arrow_head(*from, *to, pen), point, reach)
                    }
                    Form::Rectangle => {
                        area.grown(reach).contains(point) && !area.grown(-reach).contains(point)
                    }
                    Form::Oval => {
                        is_in_oval(&area.grown(reach), point)
                            && !is_in_oval(&area.grown(-reach), point)
                    }
                    Form::Blur => area.contains(point),
                }
            }
            Self::Freehand {
                is_marker,
                points,
                pen,
            } => {
                let reach = pen.line_width(*is_marker) / 2.0 + reach;
                let is_near_dot = points
                    .first()
                    .is_some_and(|dot| point.distance(*dot) <= reach);
                is_near_dot || is_near_path(points, point, reach)
            }
            Self::Text { .. } => area.grown(reach).contains(point),
            Self::Number { at, pen, .. } => point.distance(*at) <= pen.number_radius() + reach,
        }
    }

    pub fn surrounds(&self, point: Point) -> bool {
        match self {
            Self::Stretched {
                form: Form::Rectangle,
                ..
            } => self.area().contains(point),
            Self::Stretched {
                form: Form::Oval, ..
            } => is_in_oval(&self.area(), point),
            _ => false,
        }
    }

    pub fn grips(&self, unit: f32) -> Vec<(Grip, Point)> {
        match self {
            Self::Stretched { from, to, .. } if self.has_two_ends() => {
                return vec![(Grip::From, *from), (Grip::To, *to)];
            }
            Self::Text { .. } => return Vec::new(),
            _ if self.is_dot(unit) => return Vec::new(),
            _ => {}
        }
        let area = self.area();
        let shortest_side = SHORTEST_SIDE_WITH_GRIP * unit;
        let frame = area.grown(GRIP_MARGIN * unit);
        let center = frame.center();
        let columns = [
            (frame.left, true, false),
            (center.x, false, false),
            (frame.right, false, true),
        ];
        let rows = [
            (frame.top, true, false),
            (center.y, false, false),
            (frame.bottom, false, true),
        ];
        let mut grips = Vec::new();
        for (x, left, right) in columns {
            for (y, top, bottom) in rows {
                let edges = Edges {
                    left,
                    top,
                    right,
                    bottom,
                };
                let is_hidden = !(left || right) && area.width() < shortest_side
                    || !(top || bottom) && area.height() < shortest_side;
                if edges != Edges::default() && !is_hidden {
                    grips.push((Grip::Sides(edges), Point::new(x, y)));
                }
            }
        }
        grips
    }

    pub fn moved(&self, shift: Point) -> Self {
        let mut shape = self.clone();
        match &mut shape {
            Self::Stretched { from, to, .. } => {
                *from = *from + shift;
                *to = *to + shift;
            }
            Self::Freehand { points, .. } => {
                for point in points {
                    *point = *point + shift;
                }
            }
            Self::Text { at, .. } | Self::Number { at, .. } => *at = *at + shift,
        }
        shape
    }

    pub fn resized(&self, grip: Grip, shift: Point) -> Self {
        let mut shape = self.clone();
        match (&mut shape, grip) {
            (Self::Stretched { from, .. }, Grip::From) => *from = *from + shift,
            (Self::Stretched { to, .. }, Grip::To) => *to = *to + shift,
            (Self::Stretched { from, to, .. }, Grip::Sides(edges)) => {
                let old = self.area();
                let new = old.pulled(edges, shift);
                if new != old {
                    *from = Point::new(new.left, new.top);
                    *to = Point::new(new.right, new.bottom);
                }
            }
            (Self::Freehand { points, .. }, Grip::Sides(edges)) => {
                let old = self.area();
                let new = old.pulled(edges, shift);
                for point in points {
                    *point = point.carried(&old, &new);
                }
            }
            _ => {}
        }
        shape
    }
}

fn is_near_path(path: &[Point], point: Point, reach: f32) -> bool {
    path.windows(2)
        .any(|ends| point.distance_to_line(ends[0], ends[1]) <= reach)
}

fn is_in_oval(area: &Area, point: Point) -> bool {
    if area.width() <= 0.0 || area.height() <= 0.0 {
        return false;
    }
    let center = area.center();
    let x = (point.x - center.x) / area.width();
    let y = (point.y - center.y) / area.height();
    x.hypot(y) <= 0.5
}

pub fn arrow_head(from: Point, to: Point, pen: &Pen) -> [Point; 3] {
    let direction = (to.y - from.y).atan2(to.x - from.x);
    let length = pen.head_length().min(from.distance(to));
    let wing = |turn: f32| {
        let angle = direction + turn;
        to.offset(-length * angle.cos(), -length * angle.sin())
    };
    [wing(HEAD_ANGLE), to, wing(-HEAD_ANGLE)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEN: Pen = Pen {
        color: Color::RED,
        thickness: 4.0,
    };

    fn stretched(form: Form, from: (f32, f32), to: (f32, f32)) -> Shape {
        Shape::Stretched {
            form,
            from: Point::new(from.0, from.1),
            to: Point::new(to.0, to.1),
            pen: PEN,
        }
    }

    #[test]
    fn shapes_are_touched_only_by_their_lines() {
        for (form, on, off) in [
            (Form::Arrow, (50.0, 25.0), (50.0, 45.0)),
            (Form::Arrow, (81.0, 50.0), (81.0, 57.0)),
            (Form::Line, (50.0, 27.0), (90.0, 5.0)),
            (Form::Rectangle, (50.0, 1.0), (50.0, 25.0)),
            (Form::Oval, (50.0, 49.0), (2.0, 2.0)),
            (Form::Blur, (50.0, 25.0), (50.0, 52.0)),
        ] {
            let shape = stretched(form, (0.0, 0.0), (100.0, 50.0));
            assert!(shape.is_touched(Point::new(on.0, on.1), 3.0), "{form:?}");
            assert!(!shape.is_touched(Point::new(off.0, off.1), 3.0), "{form:?}");
        }
        let number = Shape::Number {
            at: Point::new(50.0, 50.0),
            value: 1,
            pen: PEN,
        };
        assert!(number.is_touched(Point::new(50.0, 65.0), 3.0));
        assert!(!number.is_touched(Point::new(62.0, 62.0), 3.0));
    }

    #[test]
    fn closed_shapes_surround_only_what_is_inside() {
        let corner = Point::new(5.0, 5.0);
        for (form, is_corner_inside) in [(Form::Rectangle, true), (Form::Oval, false)] {
            let shape = stretched(form, (0.0, 0.0), (100.0, 50.0));
            assert!(shape.surrounds(Point::new(50.0, 25.0)), "{form:?}");
            assert_eq!(shape.surrounds(corner), is_corner_inside, "{form:?}");
        }
        let line = stretched(Form::Line, (0.0, 0.0), (100.0, 50.0));
        assert!(!line.surrounds(Point::new(50.0, 20.0)));
    }

    #[test]
    fn flat_shape_can_be_stretched_again() {
        let flat = stretched(Form::Rectangle, (0.0, 30.0), (100.0, 30.0));
        let bottom = Edges {
            bottom: true,
            ..Edges::default()
        };
        let pulled = flat.resized(Grip::Sides(bottom), Point::new(7.0, 20.0));
        assert_eq!(pulled.area(), Area::sized(0.0, 30.0, 100.0, 20.0));
    }

    #[test]
    fn freehand_line_stretches_with_its_frame() {
        let points = [(10.0, 10.0), (20.0, 30.0), (30.0, 10.0)];
        let shape = Shape::Freehand {
            is_marker: false,
            points: points.map(|(x, y)| Point::new(x, y)).to_vec(),
            pen: PEN,
        };
        let edges = Edges {
            right: true,
            bottom: true,
            ..Edges::default()
        };
        let Shape::Freehand { points, .. } =
            shape.resized(Grip::Sides(edges), Point::new(20.0, 20.0))
        else {
            panic!();
        };
        let expected = [(10.0, 10.0), (30.0, 50.0), (50.0, 10.0)];
        assert_eq!(points, expected.map(|(x, y)| Point::new(x, y)));
    }

    #[test]
    fn grips_fit_the_shape() {
        for (form, to, unit, count) in [
            (Form::Blur, (0.0, 0.0), 1.0, 4),
            (Form::Blur, (20.0, 14.0), 1.0, 4),
            (Form::Blur, (20.0, 14.0), 0.25, 8),
            (Form::Blur, (100.0, 100.0), 1.0, 8),
            (Form::Line, (20.0, 14.0), 1.0, 2),
        ] {
            let grips = stretched(form, (0.0, 0.0), to).grips(unit);
            assert_eq!(grips.len(), count, "{form:?} {to:?} {unit}");
        }
        let slipped = Shape::Freehand {
            is_marker: false,
            points: vec![Point::new(9.0, 9.0), Point::new(11.0, 10.0)],
            pen: PEN,
        };
        assert_eq!(slipped.grips(1.0).len(), 0);
        assert_eq!(slipped.grips(0.1).len(), 4);
    }

    #[test]
    fn smallest_shape_depends_on_the_zoom() {
        let line = stretched(Form::Line, (0.0, 0.0), (4.0, 0.0));
        assert!(line.is_visible(1.0));
        assert!(!line.is_visible(2.0));
        assert!(stretched(Form::Line, (0.0, 0.0), (1.0, 0.0)).is_visible(0.2));
    }

    #[test]
    fn grip_pulled_back_leaves_the_shape_as_it_was() {
        let shape = stretched(Form::Rectangle, (100.0, 50.0), (0.0, 0.0));
        let right = Edges {
            right: true,
            ..Edges::default()
        };
        let still = shape.resized(Grip::Sides(right), Point::new(0.0, 9.0));
        assert_eq!(still, shape);
    }
}

use std::ops::{Add, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn offset(self, x: f32, y: f32) -> Self {
        Self::new(self.x + x, self.y + y)
    }

    pub fn rounded(self) -> Self {
        Self::new(self.x.round(), self.y.round())
    }

    pub fn distance(self, other: Self) -> f32 {
        let way = self - other;
        way.x.hypot(way.y)
    }

    pub fn distance_to_line(self, from: Self, to: Self) -> f32 {
        let (line, way) = (to - from, self - from);
        let length_squared = line.x * line.x + line.y * line.y;
        if length_squared == 0.0 {
            return self.distance(from);
        }
        let share = ((way.x * line.x + way.y * line.y) / length_squared).clamp(0.0, 1.0);
        self.distance(from.offset(line.x * share, line.y * share))
    }

    pub fn carried(self, from: &Area, to: &Area) -> Self {
        let share = |value: f32, start: f32, length: f32| {
            if length == 0.0 {
                return 0.5;
            }
            (value - start) / length
        };
        Self::new(
            to.left + to.width() * share(self.x, from.left, from.width()),
            to.top + to.height() * share(self.y, from.top, from.height()),
        )
    }
}

impl Add for Point {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        self.offset(other.x, other.y)
    }
}

impl Sub for Point {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        self.offset(-other.x, -other.y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges {
    pub left: bool,
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
}

impl Edges {
    const ALL: Self = Self {
        left: true,
        top: true,
        right: true,
        bottom: true,
    };

    pub const fn is_corner(self) -> bool {
        (self.left || self.right) && (self.top || self.bottom)
    }

    pub const fn beyond(area: &Area, point: Point) -> Self {
        Self {
            left: point.x < area.left,
            top: point.y < area.top,
            right: point.x >= area.right,
            bottom: point.y >= area.bottom,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Area {
    pub const fn sized(left: f32, top: f32, width: f32, height: f32) -> Self {
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    pub const fn around(first: Point, second: Point) -> Self {
        Self {
            left: first.x.min(second.x),
            top: first.y.min(second.y),
            right: first.x.max(second.x),
            bottom: first.y.max(second.y),
        }
    }

    pub const fn centered(center: Point, reach: f32) -> Self {
        Self {
            left: center.x - reach,
            top: center.y - reach,
            right: center.x + reach,
            bottom: center.y + reach,
        }
    }

    pub fn spanning(points: &[Point]) -> Self {
        let first = points.first().copied().unwrap_or_default();
        points
            .iter()
            .fold(Self::centered(first, 0.0), |area, point| Self {
                left: area.left.min(point.x),
                top: area.top.min(point.y),
                right: area.right.max(point.x),
                bottom: area.bottom.max(point.y),
            })
    }

    pub const fn width(&self) -> f32 {
        self.right - self.left
    }

    pub const fn height(&self) -> f32 {
        self.bottom - self.top
    }

    pub const fn center(&self) -> Point {
        Point::new(
            f32::midpoint(self.left, self.right),
            f32::midpoint(self.top, self.bottom),
        )
    }

    pub const fn contains(&self, point: Point) -> bool {
        point.x >= self.left && point.x < self.right && point.y >= self.top && point.y < self.bottom
    }

    pub const fn overlaps(&self, other: &Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    pub fn grown(&self, by: f32) -> Self {
        Self {
            left: self.left - by,
            top: self.top - by,
            right: self.right + by,
            bottom: self.bottom + by,
        }
    }

    pub fn scaled(&self, by: f32) -> Self {
        Self {
            left: self.left * by,
            top: self.top * by,
            right: self.right * by,
            bottom: self.bottom * by,
        }
    }

    pub fn moved(&self, shift: Point) -> Self {
        self.pulled(Edges::ALL, shift)
    }

    pub fn pulled(&self, edges: Edges, shift: Point) -> Self {
        let pull = |is_pulled: bool, by: f32| if is_pulled { by } else { 0.0 };
        Self {
            left: self.left + pull(edges.left, shift.x),
            top: self.top + pull(edges.top, shift.y),
            right: self.right + pull(edges.right, shift.x),
            bottom: self.bottom + pull(edges.bottom, shift.y),
        }
    }

    pub const fn normalized(&self) -> Self {
        Self::around(
            Point::new(self.left, self.top),
            Point::new(self.right, self.bottom),
        )
    }

    pub fn cut_to(&self, outer: &Self) -> Self {
        Self {
            left: self.left.clamp(outer.left, outer.right),
            top: self.top.clamp(outer.top, outer.bottom),
            right: self.right.clamp(outer.left, outer.right),
            bottom: self.bottom.clamp(outer.top, outer.bottom),
        }
    }

    pub fn kept_inside(&self, outer: &Self) -> Self {
        let x = (outer.right - self.right).min(0.0) + (outer.left - self.left).max(0.0);
        let y = (outer.bottom - self.bottom).min(0.0) + (outer.top - self.top).max(0.0);
        self.moved(Point::new(x, y))
    }

    pub fn rounded(&self) -> Self {
        Self {
            left: self.left.round(),
            top: self.top.round(),
            right: self.right.round(),
            bottom: self.bottom.round(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub scale: f32,
    pub offset: Point,
}

impl Default for View {
    fn default() -> Self {
        Self {
            scale: 1.0,
            offset: Point::default(),
        }
    }
}

impl View {
    pub fn to_picture(self, point: Point) -> Point {
        Point::new(
            (point.x - self.offset.x) / self.scale,
            (point.y - self.offset.y) / self.scale,
        )
    }

    pub fn to_screen(self, area: &Area) -> Area {
        area.scaled(self.scale).moved(self.offset)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Bounds {
    pub const fn sized(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub fn common_with(&self, other: &Self) -> Self {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Self {
            x,
            y,
            width: (self.x + self.width).min(other.x + other.width) - x,
            height: (self.y + self.height).min(other.y + other.height) - y,
        }
    }

    pub const fn relative_to(&self, origin: &Self) -> Area {
        Area::sized(
            (self.x - origin.x) as f32,
            (self.y - origin.y) as f32,
            self.width as f32,
            self.height as f32,
        )
    }
}

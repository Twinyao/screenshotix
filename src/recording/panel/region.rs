use crate::geometry::{Area, Bounds, Edges, Point};
use crate::recording::plan::Extent;
use crate::settings::video::Region;

const SMALLEST: f32 = Region::SMALLEST_SIDE as f32;
const USUAL_SHARE: f32 = 0.5;
const USUAL_LEFT: f32 = 0.25;
const USUAL_TOP: f32 = 0.172;
const HIGHEST_SHARE: f32 = 0.75;
const ROUNDING: f32 = 0.01;

pub const EXACT_SIZES: [Extent; 5] = [
    exact(1920, 1080),
    exact(1280, 720),
    exact(854, 480),
    exact(1080, 1080),
    exact(720, 1280),
];

const fn exact(width: u32, height: u32) -> Extent {
    Extent { width, height }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    pub width: u32,
    pub height: u32,
}

impl Ratio {
    pub const ALL: [Self; 4] = [
        Self::new(16, 9),
        Self::new(4, 3),
        Self::new(1, 1),
        Self::new(9, 16),
    ];

    const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    const fn share(self) -> f32 {
        self.width as f32 / self.height as f32
    }
}

pub fn usual(screen: &Area) -> Area {
    Area::sized(
        (screen.left + screen.width() * USUAL_LEFT).round(),
        (screen.top + screen.height() * USUAL_TOP).round(),
        even(screen.width() * USUAL_SHARE).max(SMALLEST),
        even(screen.height() * USUAL_SHARE).max(SMALLEST),
    )
    .kept_inside(screen)
}

pub fn bounds(area: &Area) -> Bounds {
    let Extent { width, height } = extent(area);
    let corner = Point::new(area.left, area.top).rounded();
    Bounds::sized(
        corner.x as i32,
        corner.y as i32,
        width as i32,
        height as i32,
    )
}

pub fn extent(area: &Area) -> Extent {
    Extent {
        width: area.width().round() as u32,
        height: area.height().round() as u32,
    }
}

pub fn handles(region: &Area) -> [(Edges, Point); 8] {
    let (left, right) = ([true, false, false], [false, false, true]);
    let edges = |column: usize, row: usize| Edges {
        left: left[column],
        top: left[row],
        right: right[column],
        bottom: right[row],
    };
    [
        (0, 0),
        (1, 0),
        (2, 0),
        (2, 1),
        (2, 2),
        (1, 2),
        (0, 2),
        (0, 1),
    ]
    .map(|(column, row)| {
        let center = region.center();
        let place = Point::new(
            [region.left, center.x, region.right][column],
            [region.top, center.y, region.bottom][row],
        );
        (edges(column, row), place)
    })
}

pub fn pulled(
    from: &Area,
    edges: Edges,
    shift: Point,
    ratio: Option<Ratio>,
    limits: &Area,
) -> Area {
    let end = from.pulled(edges, shift);
    let is_wide = edges.left || edges.right;
    let wish = match ratio.map(Ratio::share) {
        Some(share) if is_wide => Point::new(end.width(), end.width() / share),
        Some(share) => Point::new(end.height() * share, end.height()),
        None => Point::new(end.width(), end.height()),
    };
    let anchor = Point::new(
        if edges.left { from.right } else { from.left },
        if edges.top { from.bottom } else { from.top },
    );
    stretched(anchor, edges, wish, ratio, limits)
}

pub fn drawn(start: Point, end: Point, ratio: Option<Ratio>, limits: &Area) -> Area {
    let way = end - start;
    let edges = Edges {
        left: way.x < 0.0,
        top: way.y < 0.0,
        ..Edges::default()
    };
    let wish = Point::new(way.x.abs(), way.y.abs());
    let wish = ratio.map_or(wish, |ratio| {
        let width = wish.x.max(wish.y * ratio.share());
        Point::new(width, width / ratio.share())
    });
    stretched(start.rounded(), edges, wish, ratio, limits)
}

fn stretched(
    anchor: Point,
    edges: Edges,
    wish: Point,
    ratio: Option<Ratio>,
    limits: &Area,
) -> Area {
    let room = Point::new(
        if edges.left {
            anchor.x - limits.left
        } else {
            limits.right - anchor.x
        },
        if edges.top {
            anchor.y - limits.top
        } else {
            limits.bottom - anchor.y
        },
    );
    let size = ratio.map_or_else(
        || {
            Point::new(
                wish.x.min(room.x).max(SMALLEST),
                wish.y.min(room.y).max(SMALLEST),
            )
        },
        |ratio| {
            let share = ratio.share();
            let widest = room.x.min(room.y * share);
            let width = wish.x.min(widest).max(narrowest(share));
            Point::new(width, width / share)
        },
    );
    let (width, height) = (even(size.x), even(size.y));
    let left = if edges.left {
        anchor.x - width
    } else {
        anchor.x
    };
    let top = if edges.top {
        anchor.y - height
    } else {
        anchor.y
    };
    Area::sized(left, top, width, height).kept_inside(limits)
}

pub fn moved(from: &Area, shift: Point, limits: &Area) -> Area {
    from.moved(shift.rounded()).kept_inside(limits)
}

pub fn with_ratio(region: &Area, ratio: Ratio, screen: &Area) -> Area {
    let share = ratio.share();
    let highest = screen.height() * HIGHEST_SHARE;
    let widest = screen.width().min(highest * share);
    let width = region.width().min(widest).max(narrowest(share));
    resized(region, Point::new(width, width / share), screen)
}

pub fn resized(region: &Area, size: Point, screen: &Area) -> Area {
    let center = region.center();
    let (width, height) = (even(size.x), even(size.y));
    Area::sized(
        (center.x - width / 2.0).round(),
        (center.y - height / 2.0).round(),
        width,
        height,
    )
    .kept_inside(screen)
}

fn narrowest(share: f32) -> f32 {
    SMALLEST * share.max(1.0)
}

fn even(length: f32) -> f32 {
    ((length + ROUNDING) / 2.0).floor() * 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area::sized(0.0, 0.0, 2560.0, 1440.0);
    const REGION: Area = Area::sized(600.0, 400.0, 800.0, 450.0);
    const WIDE: Ratio = Ratio::new(16, 9);
    const RIGHT: Edges = Edges {
        left: false,
        top: false,
        right: true,
        bottom: false,
    };
    const TOP_LEFT: Edges = Edges {
        left: true,
        top: true,
        right: false,
        bottom: false,
    };

    fn size(area: &Area) -> (f32, f32) {
        (area.width(), area.height())
    }

    #[test]
    fn usual_region_is_half_of_the_screen() {
        let region = usual(&SCREEN);
        assert_eq!(size(&region), (1280.0, 720.0));
        assert_eq!((region.left, region.top), (640.0, 248.0));
        let left = Area::sized(-1366.0, 0.0, 1366.0, 768.0);
        let region = usual(&left);
        assert_eq!(size(&region), (682.0, 384.0));
        assert_eq!(region.cut_to(&left), region);
    }

    #[test]
    fn handles_stand_on_corners_and_sides() {
        let handles = handles(&REGION);
        assert_eq!(handles[0], (TOP_LEFT, Point::new(600.0, 400.0)));
        assert_eq!(handles[3], (RIGHT, Point::new(1400.0, 625.0)));
        assert_eq!(
            handles
                .iter()
                .filter(|(edges, _)| edges.is_corner())
                .count(),
            4
        );
    }

    #[test]
    fn pulled_side_keeps_the_others_and_stays_on_the_screens() {
        let region = pulled(&REGION, RIGHT, Point::new(101.0, 70.0), None, &SCREEN);
        assert_eq!(region, Area::sized(600.0, 400.0, 900.0, 450.0));
        let region = pulled(&REGION, RIGHT, Point::new(9000.0, 0.0), None, &SCREEN);
        assert_eq!(region.right, 2560.0);
        let region = pulled(&REGION, TOP_LEFT, Point::new(790.0, 440.0), None, &SCREEN);
        assert_eq!(region, Area::sized(1240.0, 690.0, 160.0, 160.0));
    }

    #[test]
    fn pulled_region_keeps_its_ratio_from_every_handle() {
        for ratio in Ratio::ALL {
            let from = with_ratio(&REGION, ratio, &SCREEN);
            for (edges, _) in handles(&from) {
                for shift in [
                    Point::new(300.0, 200.0),
                    Point::new(-317.0, -133.0),
                    Point::new(5000.0, 5000.0),
                    Point::new(-5000.0, -5000.0),
                ] {
                    let region = pulled(&from, edges, shift, Some(ratio), &SCREEN);
                    let expected = region.height() * ratio.share();
                    let name = format!("{ratio:?} {edges:?} {shift:?} {region:?}");
                    assert!((region.width() - expected).abs() < 4.0, "{name}");
                    assert_eq!(region.cut_to(&SCREEN), region, "{name}");
                    assert!(region.width().min(region.height()) >= SMALLEST, "{name}");
                    assert_eq!((region.width() % 2.0, region.height() % 2.0), (0.0, 0.0));
                }
            }
        }
    }

    #[test]
    fn new_region_is_drawn_in_every_direction() {
        let start = Point::new(1000.0, 700.0);
        let region = drawn(start, Point::new(1500.0, 1000.0), None, &SCREEN);
        assert_eq!(region, Area::sized(1000.0, 700.0, 500.0, 300.0));
        let region = drawn(start, Point::new(500.0, 400.0), None, &SCREEN);
        assert_eq!(region, Area::sized(500.0, 400.0, 500.0, 300.0));
        let region = drawn(start, Point::new(1005.0, 702.0), None, &SCREEN);
        assert_eq!(size(&region), (160.0, 160.0));
        let region = drawn(start, Point::new(1320.0, 720.0), Some(WIDE), &SCREEN);
        assert_eq!(region, Area::sized(1000.0, 700.0, 320.0, 180.0));
        let corner = Point::new(2550.0, 1430.0);
        let region = drawn(corner, Point::new(2559.0, 1439.0), None, &SCREEN);
        assert_eq!(region, Area::sized(2400.0, 1280.0, 160.0, 160.0));
    }

    #[test]
    fn exact_size_stands_around_the_old_middle() {
        let region = resized(&REGION, Point::new(1280.0, 720.0), &SCREEN);
        assert_eq!(region, Area::sized(360.0, 265.0, 1280.0, 720.0));
        let region = resized(&REGION, Point::new(2560.0, 1440.0), &SCREEN);
        assert_eq!(region, SCREEN);
    }

    #[test]
    fn upright_ratio_is_not_higher_than_most_of_the_screen() {
        let region = with_ratio(&REGION, Ratio::new(9, 16), &SCREEN);
        assert_eq!(size(&region), (606.0, 1080.0));
        let region = with_ratio(&REGION, WIDE, &SCREEN);
        assert_eq!(size(&region), (800.0, 450.0));
    }

    #[test]
    fn ratio_never_makes_a_region_too_small() {
        let small = Area::sized(600.0, 400.0, 160.0, 160.0);
        for ratio in Ratio::ALL {
            let region = with_ratio(&small, ratio, &SCREEN);
            let shortest = region.width().min(region.height());
            assert!((SMALLEST..SMALLEST + 2.0).contains(&shortest), "{ratio:?}");
        }
    }

    #[test]
    fn moved_region_stops_at_the_end_of_the_screens() {
        let region = moved(&REGION, Point::new(-900.0, 12.4), &SCREEN);
        assert_eq!(region, Area::sized(0.0, 412.0, 800.0, 450.0));
    }
}

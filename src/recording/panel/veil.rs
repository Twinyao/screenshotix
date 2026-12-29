use super::placing::{Monitor, monitor_of, whole};
use crate::geometry::{Area, Point};
use crate::recording::timeline::{Moment, SECOND};

const CORNER_WIDTH: f32 = 5.0;
const CORNER_LENGTH: f32 = 32.0;
const CORNER_INSET: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corners {
    pub outer: Area,
    pub width: f32,
    length: f32,
}

impl Corners {
    pub fn around(target: &Area, monitors: &[Monitor]) -> Option<Self> {
        let monitor = &monitors[monitor_of(monitors, target)];
        let scale = monitor.scale;
        let is_inside = target.cut_to(&monitor.area) == *target;
        let limits = if is_inside {
            monitor.area
        } else {
            whole(monitors)
        };
        if !target.overlaps(&limits) {
            return None;
        }
        let width = (CORNER_WIDTH * scale).round();
        let wish = target.rounded().grown(width);
        let inset = limits.grown(-(CORNER_INSET * scale).round());
        let kept = |is_beyond: bool, inside: f32, wish: f32| if is_beyond { inside } else { wish };
        let outer = Area {
            left: kept(wish.left < limits.left, inset.left, wish.left),
            top: kept(wish.top < limits.top, inset.top, wish.top),
            right: kept(wish.right > limits.right, inset.right, wish.right),
            bottom: kept(wish.bottom > limits.bottom, inset.bottom, wish.bottom),
        };
        let longest = (outer.width().min(outer.height()) / 2.0).floor();
        Some(Self {
            outer,
            width,
            length: (CORNER_LENGTH * scale).round().min(longest),
        })
    }

    pub fn bars(&self) -> [Area; 8] {
        let Self {
            outer,
            width,
            length,
        } = *self;
        let bar = |is_flat: bool, is_right: bool, is_low: bool| {
            let (across, down) = if is_flat {
                (length, width)
            } else {
                (width, length)
            };
            let left = if is_right {
                outer.right - across
            } else {
                outer.left
            };
            let top = if is_low {
                outer.bottom - down
            } else {
                outer.top
            };
            Area::sized(left, top, across, down)
        };
        [
            bar(true, false, false),
            bar(false, false, false),
            bar(true, true, false),
            bar(false, true, false),
            bar(true, false, true),
            bar(false, false, true),
            bar(true, true, true),
            bar(false, true, true),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leader {
    pub area: Area,
    pub seconds: i64,
    pub turn: f32,
}

impl Leader {
    pub fn new(area: Area, zero: Moment, now: Moment) -> Self {
        let left = (zero.0 - now.0).max(1);
        let seconds = (left + SECOND - 1) / SECOND;
        Self {
            area,
            seconds,
            turn: ((seconds * SECOND - left) as f64 / SECOND as f64) as f32,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Veil {
    pub lit: Option<Area>,
    pub corners: Option<Corners>,
    pub outline: Option<Area>,
    pub handles: Vec<Point>,
    pub leader: Option<Leader>,
    pub scale: f32,
}

impl Veil {
    pub fn seen_on(&self, screen: &Area) -> Self {
        let is_seen = |area: &Area| area.overlaps(screen);
        let reach = CORNER_LENGTH * self.scale;
        Self {
            lit: self
                .lit
                .filter(is_seen)
                .map(|lit| lit.cut_to(screen).rounded()),
            corners: self.corners.filter(|corners| is_seen(&corners.outer)),
            outline: self.outline.filter(is_seen),
            handles: self
                .handles
                .iter()
                .copied()
                .filter(|handle| is_seen(&Area::centered(*handle, reach)))
                .collect(),
            leader: self.leader.filter(|leader| is_seen(&leader.area)),
            scale: self.scale,
        }
    }
}

pub fn shadows(screen: &Area, lit: Option<&Area>) -> Vec<Area> {
    let Some(lit) = lit else {
        return vec![*screen];
    };
    [
        Area {
            bottom: lit.top,
            ..*screen
        },
        Area {
            top: lit.top,
            bottom: lit.bottom,
            right: lit.left,
            ..*screen
        },
        Area {
            top: lit.top,
            bottom: lit.bottom,
            left: lit.right,
            ..*screen
        },
        Area {
            top: lit.bottom,
            ..*screen
        },
    ]
    .into_iter()
    .filter(|area| area.width() > 0.0 && area.height() > 0.0)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::panel::tests::monitors;

    #[test]
    fn corners_lie_outside_a_region_and_inside_a_whole_screen() {
        let region = Area::sized(600.0, 200.0, 1000.0, 600.0);
        let corners = Corners::around(&region, &monitors()).unwrap();
        assert_eq!(corners.outer, region.grown(5.0));
        for bar in corners.bars() {
            assert!(!bar.overlaps(&region), "{bar:?}");
        }
        let corners = Corners::around(&monitors()[0].area, &monitors()).unwrap();
        assert_eq!(corners.outer, monitors()[0].area.grown(-3.0));
        let corners = Corners::around(&monitors()[1].area, &monitors()).unwrap();
        assert_eq!(corners.width, 8.0);
        assert_eq!(corners.outer, monitors()[1].area.grown(-5.0));
    }

    #[test]
    fn corners_at_the_edge_of_the_screen_stay_visible() {
        let region = Area::sized(0.0, 200.0, 1000.0, 1240.0);
        let outer = Corners::around(&region, &monitors()).unwrap().outer;
        assert_eq!((outer.left, outer.bottom), (3.0, 1437.0));
        assert_eq!((outer.top, outer.right), (195.0, 1005.0));
        let across = Area::sized(2000.0, 200.0, 1000.0, 400.0);
        let outer = Corners::around(&across, &monitors()).unwrap().outer;
        assert_eq!((outer.left, outer.right), (1995.0, 3005.0));
    }

    #[test]
    fn window_beyond_the_screens_has_no_corners() {
        let around = |left: f32| {
            let window = Area::sized(left, 200.0, 800.0, 600.0);
            Corners::around(&window, &monitors())
        };
        assert_eq!((around(-800.0), around(5120.0)), (None, None));
        for left in [-799.0, 5119.0] {
            let outer = around(left).unwrap().outer;
            assert!(outer.width() > 0.0, "{outer:?}");
        }
    }

    #[test]
    fn leader_turns_once_a_second() {
        let area = Area::sized(0.0, 0.0, 100.0, 100.0);
        let zero = Moment(3 * SECOND);
        for (now, seconds, turn) in [
            (0, 3, 0.0),
            (SECOND / 4, 3, 0.25),
            (SECOND, 2, 0.0),
            (3 * SECOND - SECOND / 2, 1, 0.5),
        ] {
            let leader = Leader::new(area, zero, Moment(now));
            assert_eq!((leader.seconds, leader.turn), (seconds, turn));
        }
        let late = Leader::new(area, zero, Moment(9 * SECOND));
        assert_eq!(late.seconds, 1);
    }

    #[test]
    fn shadows_leave_only_the_target_free() {
        let screen = Area::sized(0.0, 0.0, 100.0, 80.0);
        let lit = Area::sized(10.0, 20.0, 50.0, 30.0);
        let shadows_around = shadows(&screen, Some(&lit));
        let covered: f32 = shadows_around
            .iter()
            .map(|area| area.width() * area.height())
            .sum();
        assert_eq!(covered, 100.0 * 80.0 - 50.0 * 30.0);
        assert!(shadows_around.iter().all(|area| !area.overlaps(&lit)));
        assert_eq!(shadows(&screen, None), [screen]);
        assert_eq!(shadows(&screen, Some(&screen)), []);
    }

    #[test]
    fn other_monitor_does_not_change_with_the_target() {
        let monitors = monitors();
        let veil = |left: f32| {
            let target = Area::sized(left, 200.0, 500.0, 500.0);
            Veil {
                lit: Some(target),
                corners: Corners::around(&target, &monitors),
                outline: None,
                handles: vec![Point::new(left, 200.0)],
                leader: Some(Leader::new(target, Moment(SECOND), Moment(0))),
                scale: 1.0,
            }
        };
        let other = &monitors[1].area;
        assert_eq!(veil(100.0).seen_on(other), veil(300.0).seen_on(other));
        assert_ne!(
            veil(100.0).seen_on(&monitors[0].area),
            veil(300.0).seen_on(&monitors[0].area)
        );
    }
}

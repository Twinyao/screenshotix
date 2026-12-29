use super::sheet::{LIST_WIDTH, STRIP_HEIGHT, Sheet};
use crate::geometry::{Area, Point};
use crate::settings::video::Maker;

const EDGE: f32 = 8.0;
const FILM_GAP: f32 = 16.0;
const LOWEST_END: f32 = 4.0;
const ROOM_ABOVE: f32 = 52.0;
const GAP_ABOVE: f32 = 44.0;
const TASKBAR: f32 = 48.0;
const WARNING_GAP: f32 = 6.0;
const QUESTION_ROOM: f32 = 140.0;
const LIST_GAP: f32 = 22.0;
const BADGE_LIST_GAP: f32 = 6.0;
const LIST_EDGE: f32 = 6.0;
const LIST_INDENT: f32 = 20.0;
const LIST_ASIDE_LEFT: f32 = 16.0;
const LIST_ASIDE_RIGHT: f32 = 12.0;
const BADGE_INDENT: f32 = 24.0;
const BADGE_LIFT: f32 = 36.0;
const BADGE_ROOM: f32 = 44.0;
const BADGE_INSIDE: f32 = 8.0;
const HINT_GAP: f32 = 10.0;
const REACHABLE_SHARE: f32 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub area: Area,
    pub scale: f32,
    pub maker: Option<Maker>,
}

impl Monitor {
    pub fn scale_for(&self, sheet: &Sheet) -> f32 {
        let along = |room: f32, length: f32| room / (length + 2.0 * EDGE);
        self.scale
            .min(along(self.area.width(), sheet.width))
            .min(along(self.area.height(), sheet.height))
    }

    fn covered(&self, area: &Area) -> f32 {
        let common = area.cut_to(&self.area);
        common.width() * common.height()
    }

    fn keep(&self, area: &Area, scale: f32) -> Area {
        let kept = area.kept_inside(&self.area.grown(-EDGE * scale));
        Area::sized(
            kept.left.round(),
            kept.top.round(),
            kept.width(),
            kept.height(),
        )
    }

    fn place(&self, sheet: &Sheet, scale: f32, left: f32, top: f32) -> Area {
        let width = (sheet.width * scale).ceil();
        let height = (sheet.height * scale).ceil();
        self.keep(&Area::sized(left, top, width, height), scale)
    }
}

pub fn monitor_at(monitors: &[Monitor], point: Point) -> usize {
    let distance = |area: &Area| {
        let nearest = Point::new(
            point.x.clamp(area.left, area.right - 1.0),
            point.y.clamp(area.top, area.bottom - 1.0),
        );
        point.distance(nearest)
    };
    let distances = monitors.iter().map(|monitor| distance(&monitor.area));
    let nearest = distances.enumerate().min_by(|a, b| a.1.total_cmp(&b.1));
    nearest.map_or(0, |(index, _)| index)
}

pub fn monitor_of(monitors: &[Monitor], area: &Area) -> usize {
    let shares = monitors.iter().map(|monitor| monitor.covered(area));
    match shares
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
    {
        Some((index, share)) if share > 0.0 => index,
        _ => monitor_at(monitors, area.center()),
    }
}

pub fn whole(monitors: &[Monitor]) -> Area {
    let corners: Vec<Point> = monitors
        .iter()
        .flat_map(|Monitor { area, .. }| {
            [
                Point::new(area.left, area.top),
                Point::new(area.right, area.bottom),
            ]
        })
        .collect();
    Area::spanning(&corners)
}

pub fn is_reachable(monitors: &[Monitor], area: &Area) -> bool {
    let is_inside = area.cut_to(&whole(monitors)) == *area;
    let seen: f32 = monitors.iter().map(|monitor| monitor.covered(area)).sum();
    is_inside && seen >= area.width() * area.height() * REACHABLE_SHARE
}

pub fn film(sheet: &Sheet, target: &Area, is_whole_screen: bool, monitor: &Monitor) -> Area {
    let scale = monitor.scale_for(sheet);
    let height = STRIP_HEIGHT * scale;
    let below = target.bottom + FILM_GAP * scale;
    let is_room_above = target.top - monitor.area.top >= height + ROOM_ABOVE * scale;
    let top = if below + height <= monitor.area.bottom - LOWEST_END * scale {
        below
    } else if is_room_above {
        target.top - height - GAP_ABOVE * scale
    } else {
        let gap = if is_whole_screen { TASKBAR } else { FILM_GAP };
        target.bottom.min(monitor.area.bottom) - height - gap * scale
    };
    let left = target.center().x - sheet.width * scale / 2.0;
    monitor.place(sheet, scale, left, top)
}

pub fn moved_film(sheet: &Sheet, at: Point, monitor: &Monitor) -> Area {
    let scale = monitor.scale_for(sheet);
    let left = monitor.area.left + at.x * scale;
    let top = monitor.area.top + at.y * scale;
    monitor.place(sheet, scale, left, top)
}

pub fn warning(sheet: &Sheet, film: &Area, monitor: &Monitor) -> Area {
    let scale = monitor.scale_for(sheet);
    let height = sheet.height * scale;
    let below = film.bottom + WARNING_GAP * scale;
    let top = if below + height + EDGE * scale <= monitor.area.bottom {
        below
    } else {
        film.top - WARNING_GAP * scale - height
    };
    let left = film.center().x - sheet.width * scale / 2.0;
    monitor.place(sheet, scale, left, top)
}

pub fn question(sheet: &Sheet, film: &Area, monitor: &Monitor) -> Area {
    let scale = monitor.scale_for(sheet);
    let is_room_above = film.top - monitor.area.top > QUESTION_ROOM * scale;
    let top = if is_room_above {
        film.top - (sheet.height + EDGE) * scale
    } else {
        film.bottom + EDGE * scale
    };
    let left = film.right - sheet.width * scale;
    monitor.place(sheet, scale, left, top)
}

pub fn list(sheet: &Sheet, button: &Area, is_from_badge: bool, monitor: &Monitor) -> Area {
    let scale = monitor.scale_for(sheet);
    let Monitor { area: screen, .. } = monitor;
    let (width, height) = (LIST_WIDTH * scale, sheet.height * scale);
    let gap = if is_from_badge {
        BADGE_LIST_GAP
    } else {
        LIST_GAP
    };
    let below = button.bottom + gap * scale;
    let above = button.top - gap * scale - height;
    let edge = LIST_EDGE * scale;
    let top = if below + height <= screen.bottom - edge {
        below
    } else {
        above.max(screen.top + edge)
    };
    let left = (button.left - LIST_INDENT * scale)
        .min(screen.right - EDGE * scale - width)
        .max(screen.left + EDGE * scale);
    let is_covering = top < button.bottom && top + height > button.top;
    let left = match (is_covering, left > screen.center().x) {
        (false, _) => left,
        (true, true) => button.left - LIST_ASIDE_LEFT * scale - width,
        (true, false) => button.right + LIST_ASIDE_RIGHT * scale,
    };
    monitor.place(sheet, scale, left, top)
}

pub fn badge(sheet: &Sheet, target: &Area, monitor: &Monitor) -> Area {
    let scale = monitor.scale_for(sheet);
    let top = if target.top - monitor.area.top < BADGE_ROOM * scale {
        target.top.max(monitor.area.top) + BADGE_INSIDE * scale
    } else {
        target.top - BADGE_LIFT * scale
    };
    let left = target.left.max(monitor.area.left) + BADGE_INDENT * scale;
    monitor.place(sheet, scale, left, top)
}

pub fn hint(sheet: &Sheet, button: &Area, film: &Area, monitor: &Monitor) -> Area {
    let scale = monitor.scale_for(sheet);
    let above = film.top - (sheet.height + HINT_GAP) * scale;
    let top = if above < monitor.area.top + EDGE * scale {
        film.bottom + HINT_GAP * scale
    } else {
        above
    };
    let left = button.center().x - sheet.width * scale / 2.0;
    monitor.place(sheet, scale, left, top)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::panel::tests::monitors;

    fn monitor(left: f32, scale: f32) -> Monitor {
        Monitor {
            name: String::new(),
            area: Area::sized(left, 0.0, 2560.0, 1440.0),
            scale,
            maker: None,
        }
    }

    fn sheet(width: f32, height: f32) -> Sheet {
        Sheet {
            width,
            height,
            ..Sheet::default()
        }
    }

    #[test]
    fn film_stands_under_the_region_in_its_middle() {
        let strip = sheet(500.0, STRIP_HEIGHT);
        let region = Area::sized(600.0, 200.0, 1000.0, 600.0);
        let place = film(&strip, &region, false, &monitor(0.0, 1.0));
        assert_eq!(place, Area::sized(850.0, 816.0, 500.0, 62.0));
        let place = film(&strip, &region, false, &monitor(0.0, 1.5));
        assert_eq!(place, Area::sized(725.0, 824.0, 750.0, 93.0));
    }

    #[test]
    fn film_goes_above_or_into_the_region_without_room_below() {
        let strip = sheet(500.0, STRIP_HEIGHT);
        let monitor = monitor(0.0, 1.0);
        let low = Area::sized(600.0, 500.0, 1000.0, 900.0);
        assert_eq!(film(&strip, &low, false, &monitor).bottom, 500.0 - 44.0);
        let high = Area::sized(600.0, 60.0, 1000.0, 1340.0);
        assert_eq!(film(&strip, &high, false, &monitor).bottom, 1400.0 - 16.0);
        let screen = film(&strip, &monitor.area, true, &monitor);
        assert_eq!(screen.bottom, 1440.0 - 48.0);
        let off_screen = Area::sized(600.0, 60.0, 1000.0, 2000.0);
        assert_eq!(film(&strip, &off_screen, false, &monitor).bottom, 1424.0);
    }

    #[test]
    fn everything_stays_inside_its_monitor() {
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0, 5.0] {
            let monitor = monitor(-2560.0, scale);
            let limits = monitor.area;
            for target in [
                Area::sized(-2560.0, 0.0, 160.0, 160.0),
                Area::sized(-160.0, 1280.0, 160.0, 160.0),
                Area::sized(-2560.0, 0.0, 2560.0, 1440.0),
                Area::sized(-100.0, 700.0, 900.0, 500.0),
            ] {
                let strip = sheet(500.0, STRIP_HEIGHT);
                let strip_place = film(&strip, &target, false, &monitor);
                let quality = sheet(LIST_WIDTH, 573.0);
                for place in [
                    strip_place,
                    moved_film(&strip, Point::new(9000.0, -50.0), &monitor),
                    warning(&sheet(420.0, 40.0), &strip_place, &monitor),
                    question(&sheet(360.0, 100.0), &strip_place, &monitor),
                    list(&quality, &strip_place, false, &monitor),
                    badge(&sheet(120.0, 28.0), &target, &monitor),
                    hint(&sheet(120.0, 28.0), &strip_place, &strip_place, &monitor),
                ] {
                    assert_eq!(place.cut_to(&limits), place, "{scale} {target:?}");
                }
            }
        }
    }

    #[test]
    fn list_opens_where_there_is_room_and_never_over_its_button() {
        let monitor = monitor(0.0, 1.0);
        let high = sheet(LIST_WIDTH, 500.0);
        let button = |top: f32| Area::sized(1000.0, top, 120.0, 34.0);
        let below = list(&high, &button(300.0), false, &monitor);
        assert_eq!((below.left, below.top), (980.0, 356.0));
        let above = list(&high, &button(1300.0), false, &monitor);
        assert_eq!(above.bottom, 1278.0);
        let highest = sheet(LIST_WIDTH, 1000.0);
        let aside = list(&highest, &button(700.0), false, &monitor);
        assert_eq!(aside.left, 1132.0);
        let right = Area::sized(2000.0, 700.0, 120.0, 34.0);
        let aside = list(&highest, &right, false, &monitor);
        assert_eq!(aside.right, 1984.0);
        let from_badge = list(&high, &button(300.0), true, &monitor);
        assert_eq!(from_badge.top, 340.0);
    }

    #[test]
    fn badge_stands_above_the_region_or_inside_at_the_top() {
        let monitor = monitor(0.0, 1.0);
        let small = sheet(120.0, 28.0);
        let place = badge(&small, &Area::sized(600.0, 200.0, 500.0, 300.0), &monitor);
        assert_eq!((place.left, place.top), (624.0, 164.0));
        let place = badge(&small, &monitor.area, &monitor);
        assert_eq!((place.left, place.top), (24.0, 8.0));
    }

    #[test]
    fn warning_and_question_change_their_side_at_the_edge() {
        let monitor = monitor(0.0, 1.0);
        let text = sheet(420.0, 40.0);
        let question_sheet = sheet(360.0, 100.0);
        let high = Area::sized(900.0, 100.0, 500.0, 62.0);
        assert_eq!(warning(&text, &high, &monitor).top, 168.0);
        assert_eq!(question(&question_sheet, &high, &monitor).top, 170.0);
        let low = Area::sized(900.0, 1370.0, 500.0, 62.0);
        assert_eq!(warning(&text, &low, &monitor).bottom, 1364.0);
        let place = question(&question_sheet, &low, &monitor);
        assert_eq!((place.right, place.bottom), (1400.0, 1362.0));
    }

    #[test]
    fn warning_never_touches_the_film() {
        let (strip, text) = (sheet(500.0, STRIP_HEIGHT), sheet(420.0, 40.0));
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let monitor = monitor(0.0, scale);
            for top in 0..=1440 {
                let at = Point::new(900.0 / scale, top as f32 / scale);
                let film = moved_film(&strip, at, &monitor);
                let place = warning(&text, &film, &monitor);
                let gap = (place.top - film.bottom).max(film.top - place.bottom);
                assert!(gap >= WARNING_GAP * scale - 1.0, "{scale} {top} {gap}");
            }
        }
    }

    #[test]
    fn region_is_reachable_while_most_of_it_is_seen() {
        let [main, mut low] = monitors();
        low.area = Area::sized(2560.0, 0.0, 1000.0, 300.0);
        let monitors = [main, low];
        let is_reachable =
            |left, top| is_reachable(&monitors, &Area::sized(left, top, 300.0, 300.0));
        for (left, top) in [(0.0, 0.0), (2410.0, 0.0), (2410.0, 900.0), (3000.0, 150.0)] {
            assert!(is_reachable(left, top), "{left} {top}");
        }
        for (left, top) in [(2420.0, 900.0), (3000.0, 160.0), (3261.0, 0.0), (0.0, -1.0)] {
            assert!(!is_reachable(left, top), "{left} {top}");
        }
    }

    #[test]
    fn monitor_is_found_by_a_point_and_by_an_area() {
        let monitors = monitors();
        assert_eq!(monitor_at(&monitors, Point::new(2559.0, 5.0)), 0);
        assert_eq!(monitor_at(&monitors, Point::new(2560.0, 5.0)), 1);
        assert_eq!(monitor_at(&monitors, Point::new(9000.0, 5000.0)), 1);
        let across = Area::sized(2400.0, 0.0, 400.0, 300.0);
        assert_eq!(monitor_of(&monitors, &across), 1);
        let outside = Area::sized(-900.0, 0.0, 400.0, 300.0);
        assert_eq!(monitor_of(&monitors, &outside), 0);
        assert_eq!(whole(&monitors), Area::sized(0.0, 0.0, 5120.0, 1440.0));
    }
}

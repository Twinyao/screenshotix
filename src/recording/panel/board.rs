mod scene;
#[cfg(test)]
mod tests;

use std::mem;

pub use self::scene::{Kind, Placed, Scene};

use super::lists;
use super::placing::{self, Monitor};
use super::region::{self, Ratio};
use super::sheet::{Ruler, track_of};
use super::{Aim, Button, Choice, List, Order, Stage, Status, Warning};
use crate::editor::{Pointer, pointer_of};
use crate::geometry::{Area, Bounds, Edges, Point};
use crate::recording::Subject;
use crate::recording::capture::Target;
use crate::recording::director::State;
use crate::recording::plan::{Encoding, Extent};
use crate::recording::timeline::{MILLISECOND, MediaTime, Moment, SECOND};
use crate::settings::video::{Compression, Quality, Region, Video};
use crate::win;

const HANDLE_REACH: f32 = 10.0;
const DRAG_START: f32 = 3.0;
const MEASURED_AFTER: i64 = 10;
const LITTLE_MINUTES: u64 = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub handle: isize,
    pub title: String,
    pub area: Area,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    MoveFilm { grabbed: Point },
    MoveRegion { from: Area },
    PullRegion { from: Area, edges: Edges },
    DrawRegion,
    Bitrate,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    action: Action,
    start: Point,
    has_begun: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Moved {
    monitor: usize,
    at: Point,
}

pub struct Board {
    pub orders: Vec<Order>,
    monitors: Vec<Monitor>,
    has_new_monitors: bool,
    windows: Vec<Candidate>,
    video: Video,
    offered: Vec<Compression>,
    aim: Aim,
    region: Area,
    ratio: Option<Ratio>,
    window: Option<Candidate>,
    is_window_seen: bool,
    screen: usize,
    status: Status,
    is_starting: bool,
    is_over: bool,
    anchor: Option<Area>,
    moved: Option<Moved>,
    list: Option<List>,
    is_asking: bool,
    dismissed: Option<Warning>,
    cursor: Option<Point>,
    hovered: Option<Button>,
    hovered_window: Option<isize>,
    drag: Option<Drag>,
    clicked: Option<Moment>,
}

impl Board {
    pub fn new(
        subject: Subject,
        video: Video,
        offered: Vec<Compression>,
        monitors: Vec<Monitor>,
        cursor: Point,
    ) -> Self {
        let aim = match subject {
            Subject::Region | Subject::Same => Aim::Region,
            Subject::Window => Aim::Window,
            Subject::Screen => Aim::Screen,
        };
        let screen = placing::monitor_at(&monitors, cursor);
        let region = region::usual(&monitors[screen].area);
        let mut board = Self {
            orders: Vec::new(),
            monitors,
            has_new_monitors: false,
            windows: Vec::new(),
            video,
            offered,
            aim,
            region,
            ratio: None,
            window: None,
            is_window_seen: false,
            screen,
            status: Status {
                stage: Stage::Choosing,
                time: MediaTime(0),
                bytes: 0,
                room: u64::MAX,
                warning: None,
            },
            is_starting: false,
            is_over: false,
            anchor: None,
            moved: None,
            list: None,
            is_asking: false,
            dismissed: None,
            cursor: Some(cursor),
            hovered: None,
            hovered_window: None,
            drag: None,
            clicked: None,
        };
        let last = board.last_region();
        board.region = last.unwrap_or(board.region);
        if subject == Subject::Same && last.is_some() {
            board.start();
        }
        board
    }

    pub fn monitors(&self) -> &[Monitor] {
        &self.monitors
    }

    pub fn is_counting(&self) -> bool {
        matches!(self.status.stage, Stage::Running(State::Counting { .. }))
    }

    pub fn is_escape_wanted(&self) -> bool {
        !self.is_over && (self.is_veiled() || self.is_asking)
    }

    pub fn is_window_wanted(&self) -> bool {
        !self.is_over && self.is_veiled() && self.aim == Aim::Window
    }

    pub fn followed_window(&self) -> Option<isize> {
        let is_followed = !self.is_over && !self.is_veiled() && self.aim == Aim::Window;
        let window = self.window.as_ref().filter(|_| is_followed);
        window.map(|window| window.handle)
    }

    fn is_veiled(&self) -> bool {
        self.is_choosing() || self.is_counting() || self.is_starting
    }

    fn is_choosing(&self) -> bool {
        self.status.stage == Stage::Choosing && !self.is_starting && !self.is_over
    }

    fn is_paused(&self) -> bool {
        self.status.stage == Stage::Running(State::Paused)
    }

    fn recorded_state(&self) -> Option<State> {
        match self.status.stage {
            Stage::Running(state @ (State::Preparing | State::Recording | State::Paused)) => {
                Some(state)
            }
            _ => None,
        }
    }

    pub fn take(&mut self, status: Status) {
        if status.warning != self.status.warning {
            self.dismissed = None;
        }
        let was_choosing = self.is_choosing();
        self.status = status;
        self.is_starting &= status.stage == Stage::Choosing;
        self.is_asking &= self.recorded_state().is_some();
        self.mend_region();
        if self.is_choosing() != was_choosing {
            self.release();
            self.list = None;
            self.hovered = None;
            self.hovered_window = None;
        }
    }

    pub fn offer(&mut self, offered: Vec<Compression>) {
        self.offered = offered;
    }

    pub fn see(&mut self, windows: Vec<Candidate>) {
        self.windows = windows;
        let Some(chosen) = &self.window else {
            return;
        };
        let mut windows = self.windows.iter();
        let found = windows.find(|window| window.handle == chosen.handle);
        match found.cloned() {
            Some(window) => self.take_window(window),
            None if self.is_choosing() => self.window = None,
            None => self.is_window_seen = false,
        }
    }

    fn take_window(&mut self, window: Candidate) {
        self.screen = placing::monitor_of(&self.monitors, &window.area);
        self.window = Some(window);
        self.is_window_seen = true;
    }

    pub fn follow(&mut self, area: Option<Area>) {
        self.is_window_seen = area.is_some();
        if let (Some(window), Some(area)) = (&mut self.window, area) {
            window.area = area;
        }
    }

    pub fn rearrange(&mut self, monitors: Vec<Monitor>) {
        if monitors == self.monitors || monitors.is_empty() {
            return;
        }
        let name = &self.monitors[self.screen].name;
        let same = monitors.iter().position(|monitor| monitor.name == *name);
        self.screen = same.unwrap_or_else(|| {
            let cursor = self.cursor.unwrap_or_default();
            placing::monitor_at(&monitors, cursor)
        });
        self.release();
        self.monitors = monitors;
        self.has_new_monitors = true;
        self.moved = None;
        self.mend_region();
    }

    fn mend_region(&mut self) {
        let is_due = self.is_choosing() && mem::take(&mut self.has_new_monitors);
        if is_due && !placing::is_reachable(&self.monitors, &self.region) {
            self.region = region::usual(&self.monitors[self.screen].area);
        }
    }

    fn last_region(&self) -> Option<Area> {
        let Region(bounds) = self.video.last_region?;
        let region = bounds.relative_to(&Bounds::default());
        placing::is_reachable(&self.monitors, &region).then_some(region)
    }

    fn area(&self) -> Option<Area> {
        match self.aim {
            Aim::Region => Some(self.region),
            Aim::Window => self.window.as_ref().map(|window| window.area),
            Aim::Screen => Some(self.monitors[self.screen].area),
        }
    }

    fn target(&self) -> Option<Target> {
        match self.aim {
            Aim::Region => Some(Target::Region(region::bounds(&self.region))),
            Aim::Window => self
                .window
                .as_ref()
                .map(|window| Target::Window(window.handle)),
            Aim::Screen => Some(Target::Screen(self.monitors[self.screen].name.clone())),
        }
    }

    fn film_target(&self) -> Option<Area> {
        let anchor = self.anchor.filter(|_| !self.is_choosing());
        anchor.or_else(|| self.area())
    }

    fn home(&self) -> usize {
        self.film_target().map_or(self.screen, |area| {
            placing::monitor_of(&self.monitors, &area)
        })
    }

    fn limits(&self) -> Area {
        placing::whole(&self.monitors)
    }

    fn encoding(&self) -> Encoding<'_> {
        let monitor = &self.monitors[self.home()];
        Encoding {
            video: &self.video,
            offered: &self.offered,
            screen: region::extent(&monitor.area),
            source: self.area().as_ref().map(region::extent),
            home: monitor.maker,
        }
    }

    fn little_minutes(&self) -> Option<u32> {
        let seconds = self.status.time.0 / SECOND;
        let speed = if seconds >= MEASURED_AFTER {
            self.status.bytes / seconds as u64
        } else {
            self.encoding().bytes_per_second()
        };
        let minutes = self.status.room / (speed.max(1) * 60);
        (minutes < LITTLE_MINUTES).then_some(minutes as u32)
    }

    fn seen_area(&self) -> Option<Area> {
        let is_seen = self.aim != Aim::Window || self.is_window_seen;
        self.area().filter(|_| is_seen)
    }

    pub fn settled_scene(&mut self, ruler: &Ruler<'_>, now: Moment) -> Scene {
        let scene = self.scene(ruler, now);
        let Some(cursor) = self.cursor.filter(|_| self.drag.is_none()) else {
            return scene;
        };
        let hovered = (self.hovered, self.hovered_window);
        self.move_to(cursor, &scene);
        if hovered == (self.hovered, self.hovered_window) {
            return scene;
        }
        self.scene(ruler, now)
    }

    pub fn move_to(&mut self, point: Point, scene: &Scene) {
        self.cursor = Some(point);
        if self.drag.is_some() {
            self.drag_to(point, scene);
            return;
        }
        let sheet = scene.at(point);
        self.hovered = sheet.and_then(|sheet| sheet.button_at(point));
        let is_free = sheet.is_none() && self.list.is_none() && self.is_choosing();
        self.hovered_window = (is_free && self.aim == Aim::Window)
            .then(|| self.window_at(point).map(|window| window.handle))
            .flatten();
    }

    pub fn leave(&mut self) {
        if self.drag.is_none() {
            self.cursor = None;
            self.hovered = None;
            self.hovered_window = None;
        }
    }

    fn window_at(&self, point: Point) -> Option<&Candidate> {
        let mut windows = self.windows.iter();
        windows.find(|window| window.area.contains(point))
    }

    pub fn press(&mut self, point: Point, scene: &Scene, now: Moment) {
        self.release();
        self.move_to(point, scene);
        let Some(sheet) = scene.at(point) else {
            self.press_beside(point, now);
            return;
        };
        let button = sheet.button_at(point);
        if self.list.is_some()
            && button.is_none()
            && matches!(sheet.kind, Kind::Badge | Kind::Warning)
        {
            self.list = None;
        }
        match button {
            Some(Button::Bitrate) => {
                self.begin(Action::Bitrate, point);
                self.drag_to(point, scene);
            }
            Some(button) => {
                self.clicked = Some(now);
                self.click(button);
            }
            None if sheet.kind == Kind::Film => {
                let corner = Point::new(sheet.place.left, sheet.place.top);
                let way = point - corner;
                let grabbed = Point::new(way.x / sheet.scale, way.y / sheet.scale);
                self.begin(Action::MoveFilm { grabbed }, point);
            }
            None => {}
        }
    }

    const fn begin(&mut self, action: Action, start: Point) {
        self.drag = Some(Drag {
            action,
            start,
            has_begun: matches!(action, Action::Bitrate),
        });
    }

    fn press_beside(&mut self, point: Point, now: Moment) {
        if self.is_counting() {
            let is_inside = self.area().is_some_and(|area| area.contains(point));
            if is_inside && !self.is_double_click(now) {
                self.orders.push(Order::SkipCountdown);
            }
            return;
        }
        if !self.is_choosing() || self.list.take().is_some() {
            return;
        }
        match self.aim {
            Aim::Region => {
                let from = self.region;
                let action = match self.edges_at(point) {
                    Some(edges) => Action::PullRegion { from, edges },
                    None if from.contains(point) => Action::MoveRegion { from },
                    None => Action::DrawRegion,
                };
                self.begin(action, point);
            }
            Aim::Window => {
                if let Some(window) = self.window_at(point).cloned() {
                    self.take_window(window);
                    self.hovered_window = None;
                    self.moved = None;
                }
            }
            Aim::Screen => {
                let screen = placing::monitor_at(&self.monitors, point);
                if screen != self.screen {
                    self.screen = screen;
                    self.moved = None;
                }
            }
        }
    }

    fn is_double_click(&self, now: Moment) -> bool {
        let limit = win::double_click_time().as_millis() as i64 * MILLISECOND;
        self.clicked
            .is_some_and(|clicked| now.0 - clicked.0 < limit)
    }

    fn edges_at(&self, point: Point) -> Option<Edges> {
        let reach = HANDLE_REACH * self.monitors[self.home()].scale;
        region::handles(&self.region)
            .into_iter()
            .find(|(_, place)| place.distance(point) <= reach)
            .map(|(edges, _)| edges)
    }

    fn drag_to(&mut self, point: Point, scene: &Scene) {
        let monitor = placing::monitor_at(&self.monitors, point);
        let scale = self.monitors[monitor].scale;
        let Some(drag) = &mut self.drag else {
            return;
        };
        drag.has_begun |= point.distance(drag.start) > DRAG_START * scale;
        let Drag {
            action,
            start,
            has_begun: true,
        } = *drag
        else {
            return;
        };
        let shift = point - start;
        let limits = self.limits();
        match action {
            Action::MoveFilm { grabbed } => {
                self.list = None;
                self.moved = scene.film().map(|film| {
                    let Monitor { area, .. } = self.monitors[monitor];
                    let scale = self.monitors[monitor].scale_for(&film.sheet);
                    let way = point - Point::new(area.left, area.top);
                    let at = Point::new(way.x / scale, way.y / scale) - grabbed;
                    Moved { monitor, at }
                });
                return;
            }
            Action::Bitrate => {
                if let Some((sheet, area)) = scene.find(Button::Bitrate) {
                    let slider = area.scaled(1.0 / sheet.scale);
                    let track = track_of(&slider);
                    let share = (point.x / sheet.scale - track.left) / track.width();
                    self.video.bitrate = lists::bitrate_at(share);
                }
                return;
            }
            Action::MoveRegion { from } => self.region = region::moved(&from, shift, &limits),
            Action::PullRegion { from, edges } => {
                self.region = region::pulled(&from, edges, shift, self.ratio, &limits);
            }
            Action::DrawRegion => {
                self.region = region::drawn(start, point, self.ratio, &limits);
            }
        }
        self.moved = None;
    }

    pub fn release(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if drag.action == Action::Bitrate {
            let bitrate = self.video.bitrate;
            self.orders.push(Order::Change(Choice::Bitrate(bitrate)));
        }
    }

    pub fn escape(&mut self) {
        self.release();
        if self.list.take().is_some() || mem::take(&mut self.is_asking) || self.is_over {
            return;
        }
        if self.is_choosing() {
            self.orders.push(Order::Close);
        } else if self.is_veiled() {
            self.is_starting = false;
            self.mend_region();
            self.orders.push(Order::CancelCountdown);
        }
    }

    fn click(&mut self, button: Button) {
        match button {
            Button::Close => self.orders.push(Order::Close),
            Button::Open(list) => {
                self.list = (self.list != Some(list)).then_some(list);
            }
            Button::Record => self.start(),
            Button::Pause if self.is_paused() => self.orders.push(Order::Resume),
            Button::Pause => self.orders.push(Order::Pause),
            Button::Ask => self.is_asking = !self.is_asking,
            Button::Keep => self.is_asking = false,
            Button::Stop => self.end(Order::Stop),
            Button::Delete => self.end(Order::Delete),
            Button::StartAgain => {
                self.is_asking = false;
                self.orders.push(Order::StartAgain);
            }
            Button::Dismiss => self.dismissed = self.status.warning,
            Button::Aim(aim) => self.choose(aim),
            Button::SameRegion => {
                self.region = self.last_region().unwrap_or(self.region);
                self.choose(Aim::Region);
            }
            Button::Ratio(ratio) => {
                self.ratio = ratio;
                if let Some(ratio) = ratio {
                    let screen = self.monitors[self.home()].area;
                    self.region = region::with_ratio(&self.region, ratio, &screen);
                    self.moved = None;
                }
            }
            Button::Exact(Extent { width, height }) => {
                let size = Point::new(width as f32, height as f32);
                let screen = self.monitors[self.home()].area;
                self.ratio = None;
                self.region = region::resized(&self.region, size, &screen);
                self.moved = None;
            }
            Button::Size(size) => self.change(Choice::Size(size)),
            Button::Rate(rate) => self.change(Choice::Rate(rate)),
            Button::Quality(quality) => {
                if quality == Quality::Own && self.video.quality != Quality::Own {
                    let megabits = self.encoding().megabits();
                    self.change(Choice::Bitrate(megabits));
                }
                self.change(Choice::Quality(quality));
            }
            Button::Compression(compression) => self.change(Choice::Compression(compression)),
            Button::Countdown(countdown) => self.change(Choice::Countdown(countdown)),
            Button::Cursor => self.change(Choice::Cursor(!self.video.is_cursor_shown)),
            Button::Bitrate => {}
        }
    }

    fn change(&mut self, choice: Choice) {
        choice.apply_to(&mut self.video);
        self.orders.push(Order::Change(choice));
    }

    fn choose(&mut self, aim: Aim) {
        let cursor = self.cursor.unwrap_or_default();
        self.screen = placing::monitor_at(&self.monitors, cursor);
        self.aim = aim;
        self.list = None;
        self.moved = None;
    }

    pub fn start(&mut self) {
        let Some(target) = self.target().filter(|_| self.is_choosing()) else {
            return;
        };
        self.release();
        if let Target::Region(bounds) = target {
            self.change(Choice::LastRegion(Region(bounds)));
        }
        self.anchor = self.area();
        self.list = None;
        self.hovered = None;
        self.is_starting = true;
        self.orders.push(Order::Start {
            target,
            video: Box::new(self.video.clone()),
        });
    }

    fn end(&mut self, order: Order) {
        self.is_over = true;
        self.is_asking = false;
        self.orders.push(order);
    }

    pub fn pointer(&self, scene: &Scene) -> Pointer {
        match self.drag.map(|drag| drag.action) {
            Some(Action::MoveFilm { .. } | Action::MoveRegion { .. }) => return Pointer::Move,
            Some(Action::PullRegion { edges, .. }) => return pointer_of(edges),
            Some(Action::DrawRegion) => return Pointer::Cross,
            Some(Action::Bitrate) => return Pointer::Hand,
            None => {}
        }
        if self.hovered.is_some() {
            return Pointer::Hand;
        }
        let Some(cursor) = self.cursor else {
            return Pointer::Arrow;
        };
        if let Some(sheet) = scene.at(cursor) {
            return if sheet.kind == Kind::Film {
                Pointer::Move
            } else {
                Pointer::Arrow
            };
        }
        if self.is_counting() {
            let area = self.area();
            let is_inside = area.is_some_and(|area| area.contains(cursor));
            return if is_inside {
                Pointer::Hand
            } else {
                Pointer::Arrow
            };
        }
        if !self.is_choosing() || self.list.is_some() {
            return Pointer::Arrow;
        }
        match self.aim {
            Aim::Region => match self.edges_at(cursor) {
                Some(edges) => pointer_of(edges),
                None if self.region.contains(cursor) => Pointer::Move,
                None => Pointer::Cross,
            },
            Aim::Window if self.hovered_window.is_some() => Pointer::Hand,
            Aim::Screen if placing::monitor_at(&self.monitors, cursor) != self.screen => {
                Pointer::Hand
            }
            Aim::Window | Aim::Screen => Pointer::Arrow,
        }
    }
}

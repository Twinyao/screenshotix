mod board;
mod control;
mod drawing;
mod film;
mod glass;
mod lists;
mod panes;
mod placing;
mod region;
mod sheet;
mod veil;

#[cfg(test)]
mod tests;

use std::io;
use std::mem;
use std::ptr::null_mut;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows_core::Result;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::HMONITOR;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostMessageW, TranslateMessage,
};

use self::board::{Board, Candidate, Scene};
use self::control::{
    Control, Input, NOTICE_MESSAGE, hold_escape, hook_on_foreground, hook_on_window, next_input,
};
use self::panes::Panes;
use self::placing::Monitor;
use self::region::Ratio;
use crate::canvas::Graphics;
use crate::geometry::{Area, Bounds};
use crate::recording::Subject;
use crate::recording::capture::{Target, displays};
use crate::recording::director::State;
use crate::recording::gpu::adapter_of;
use crate::recording::plan::Extent;
use crate::recording::timeline::{MediaTime, Moment};
use crate::settings::video::{Compression, Countdown, Quality, Rate, Region, Size, Video};
use crate::win::EventHook;
use crate::{capture, desktop, overlay};

const ANIMATION_PERIOD_MS: u32 = 15;
const WATCH_PERIOD_MS: u32 = 200;
const WATCH_PERIOD: Duration = Duration::from_millis(WATCH_PERIOD_MS as u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Aim {
    Region,
    Window,
    Screen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Size(Size),
    Rate(Rate),
    Quality(Quality),
    Bitrate(u32),
    Compression(Compression),
    Countdown(Countdown),
    Cursor(bool),
    LastRegion(Region),
}

impl Choice {
    pub const fn apply_to(self, video: &mut Video) {
        match self {
            Self::Size(size) => video.size = size,
            Self::Rate(rate) => video.rate = rate,
            Self::Quality(quality) => video.quality = quality,
            Self::Bitrate(megabits) => video.bitrate = megabits,
            Self::Compression(compression) => video.compression = Some(compression),
            Self::Countdown(countdown) => video.countdown = countdown,
            Self::Cursor(is_shown) => video.is_cursor_shown = is_shown,
            Self::LastRegion(region) => video.last_region = Some(region),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Change(Choice),
    Start { target: Target, video: Box<Video> },
    SkipCountdown,
    CancelCountdown,
    Pause,
    Resume,
    StartAgain,
    Delete,
    Stop,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Choosing,
    Running(State),
    Saving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    NextFile,
    FileLost,
    NotStored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub stage: Stage,
    pub time: MediaTime,
    pub bytes: u64,
    pub room: u64,
    pub warning: Option<Warning>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum List {
    Target,
    Quality,
    More,
    Ratio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Close,
    Open(List),
    Record,
    Pause,
    Ask,
    Stop,
    Delete,
    StartAgain,
    Keep,
    Dismiss,
    Aim(Aim),
    SameRegion,
    Size(Size),
    Rate(Rate),
    Quality(Quality),
    Bitrate,
    Compression(Compression),
    Countdown(Countdown),
    Cursor,
    Ratio(Option<Ratio>),
    Exact(Extent),
}

#[cfg_attr(test, derive(Debug))]
pub(super) enum Notice {
    Status(Status),
    Offers(Vec<Compression>),
    Start,
    Close,
}

#[derive(Clone)]
pub struct Remote {
    window: isize,
    notices: Sender<Notice>,
}

impl Remote {
    pub fn show(&self, status: Status) {
        self.send(Notice::Status(status));
    }

    pub fn offer(&self, encoders: Vec<Compression>) {
        self.send(Notice::Offers(encoders));
    }

    pub fn start(&self) {
        self.send(Notice::Start);
    }

    pub fn close(&self) {
        self.send(Notice::Close);
    }

    #[cfg(test)]
    pub(super) fn fake() -> (Self, Receiver<Notice>) {
        let (notices, sent) = channel();
        let remote = Self { window: 0, notices };
        (remote, sent)
    }

    fn send(&self, notice: Notice) {
        if self.notices.send(notice).is_ok() {
            unsafe { PostMessageW(self.window as HWND, NOTICE_MESSAGE, 0, 0) };
        }
    }
}

type Report = Box<dyn FnMut(Order, Moment)>;

pub struct Panel {
    board: Board,
    control: Control,
    notices: Receiver<Notice>,
    report: Report,
    foreground: Option<EventHook>,
    followed: Option<(isize, Option<EventHook>)>,
    is_closing: bool,
}

impl Panel {
    pub fn new(
        subject: Subject,
        video: Video,
        offered: Vec<Compression>,
        report: impl FnMut(Order, Moment) + 'static,
    ) -> io::Result<(Self, Remote)> {
        let cursor = overlay::cursor_in(&Bounds::default());
        let board = Board::new(subject, video, offered, monitors(), cursor);
        Self::with_board(board, hold_escape, report)
    }

    fn with_board(
        board: Board,
        hold_escape: fn(HWND, bool),
        report: impl FnMut(Order, Moment) + 'static,
    ) -> io::Result<(Self, Remote)> {
        let control = Control::new(hold_escape)?;
        let (sender, notices) = channel();
        let remote = Remote {
            window: control.window as isize,
            notices: sender,
        };
        let panel = Self {
            board,
            control,
            notices,
            report: Box::new(report),
            foreground: None,
            followed: None,
            is_closing: false,
        };
        Ok((panel, remote))
    }

    pub fn run(mut self) -> Result<()> {
        let graphics = Graphics::new()?;
        let ruler = drawing::ruler(&graphics);
        let mut panes = Panes::new(&graphics)?;
        let mut scene = Scene::default();
        let mut seen = Instant::now();
        let mut message = MSG::default();
        self.foreground = Some(hook_on_foreground());
        self.see_windows();
        loop {
            while let Some(input) = next_input() {
                self.handle(input, &scene, &panes);
                self.send_orders();
                if self.is_closing {
                    return Ok(());
                }
                if !matches!(input, Input::Move(_)) {
                    scene = self.board.settled_scene(&ruler, Moment::now());
                }
            }
            self.send_orders();
            if self.board.is_window_wanted() && seen.elapsed() >= WATCH_PERIOD {
                self.see_windows();
                seen = Instant::now();
            }
            scene = self.board.settled_scene(&ruler, Moment::now());
            if panes.show(&scene, self.board.monitors()).is_err() {
                drop(panes);
                panes = Panes::new(&graphics)?;
                panes.show(&scene, self.board.monitors())?;
            }
            self.prepare_waiting();
            overlay::show_pointer(self.board.pointer(&scene));
            if unsafe { GetMessageW(&raw mut message, null_mut(), 0, 0) } <= 0 {
                return Ok(());
            }
            unsafe {
                TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
    }

    fn handle(&mut self, input: Input, scene: &Scene, panes: &Panes<'_>) {
        match input {
            Input::Press(point) => self.board.press(point, scene, Moment::of_message()),
            Input::Move(point) => self.board.move_to(point, scene),
            Input::Leave => self.board.leave(),
            Input::Release => self.board.release(),
            Input::Escape => self.board.escape(),
            Input::Notice => self.take_notices(),
            Input::MonitorsChanged => self.board.rearrange(monitors()),
            Input::WindowChanged => self.follow_window(),
            Input::ForegroundChanged => panes.raise(),
            Input::Tick => {}
        }
    }

    fn take_notices(&mut self) {
        while let Ok(notice) = self.notices.try_recv() {
            match notice {
                Notice::Status(status) => self.board.take(status),
                Notice::Offers(encoders) => self.board.offer(encoders),
                Notice::Start => self.board.start(),
                Notice::Close => self.is_closing = true,
            }
        }
    }

    fn send_orders(&mut self) {
        for order in mem::take(&mut self.board.orders) {
            self.is_closing |= order == Order::Close;
            (self.report)(order, Moment::now());
        }
    }

    fn see_windows(&mut self) {
        if self.board.is_window_wanted() {
            self.board.see(candidates());
        }
    }

    fn follow_window(&mut self) {
        if let Some(window) = self.board.followed_window() {
            self.board.follow(visible_area(window));
        }
    }

    fn prepare_waiting(&mut self) {
        self.control.listen_to_escape(self.board.is_escape_wanted());
        let period = if self.board.is_counting() {
            Some(ANIMATION_PERIOD_MS)
        } else {
            self.board.is_window_wanted().then_some(WATCH_PERIOD_MS)
        };
        self.control.tick_every(period);
        let followed = self.board.followed_window();
        if followed != self.followed.as_ref().map(|(window, _)| *window) {
            self.followed = followed.map(|window| (window, hook_on_window(window)));
            self.follow_window();
        }
    }
}

fn monitors() -> Vec<Monitor> {
    let monitors: Vec<Monitor> = displays()
        .into_iter()
        .map(|display| Monitor {
            name: display.name,
            area: display.bounds.relative_to(&Bounds::default()),
            scale: capture::scale_of(display.monitor as HMONITOR),
            maker: adapter_of(display.monitor)
                .ok()
                .and_then(|adapter| adapter.maker),
        })
        .collect();
    if !monitors.is_empty() {
        return monitors;
    }
    vec![Monitor {
        name: String::new(),
        area: capture::all_screens().relative_to(&Bounds::default()),
        scale: 1.0,
        maker: None,
    }]
}

fn candidates() -> Vec<Candidate> {
    desktop::windows(&Bounds::default())
        .into_iter()
        .map(|window| Candidate {
            area: visible_area(window.handle).unwrap_or(window.area),
            handle: window.handle,
            title: window.title,
        })
        .collect()
}

fn visible_area(window: isize) -> Option<Area> {
    let window = window as HWND;
    let frame = desktop::frame(window).filter(|_| desktop::is_seen(window))?;
    Some(frame.relative_to(&Bounds::default()))
}

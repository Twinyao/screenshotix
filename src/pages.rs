use std::ptr::null_mut;
use std::thread;

use windows_sys::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DispatchMessageW, GetMessageW, MSG, WM_APP,
};

use crate::win;

const LISTENER_CLASS: &str = "ScreenshotixPages";
const OPEN_REQUEST: u32 = WM_APP + 1;
const CLOSE_REQUEST: u32 = WM_APP + 2;
const RELOAD_REQUEST: u32 = WM_APP + 3;
const MINIMIZE_REQUEST: u32 = WM_APP + 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Capture,
    History,
    Settings,
    About,
    Updates,
}

impl Page {
    const ALL: [(Self, &'static str); 5] = [
        (Self::Capture, "capture"),
        (Self::History, "history"),
        (Self::Settings, "settings"),
        (Self::About, "about"),
        (Self::Updates, "updates"),
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, other)| *other == name)
            .map(|(page, _)| *page)
    }

    pub const fn name(self) -> &'static str {
        Self::ALL[self as usize].1
    }
}

#[derive(Clone, Copy)]
pub enum Request {
    Open(Page),
    Close,
    Reload,
    Minimize,
}

pub fn send(request: Request) -> bool {
    let (message, detail) = match request {
        Request::Open(page) => (OPEN_REQUEST, page as usize),
        Request::Close => (CLOSE_REQUEST, 0),
        Request::Reload => (RELOAD_REQUEST, 0),
        Request::Minimize => (MINIMIZE_REQUEST, 0),
    };
    win::post(LISTENER_CLASS, message, detail)
}

pub fn is_open() -> bool {
    win::find_window(LISTENER_CLASS).is_some()
}

pub fn listen(on_request: impl Fn(Request) + Send + 'static) {
    thread::spawn(move || {
        if win::create_hidden_window(LISTENER_CLASS, Some(DefWindowProcW)).is_err() {
            return;
        }
        let mut message = MSG::default();
        while unsafe { GetMessageW(&raw mut message, null_mut(), 0, 0) } > 0 {
            let request = match message.message {
                OPEN_REQUEST => Page::ALL
                    .get(message.wParam)
                    .map(|(page, _)| Request::Open(*page)),
                CLOSE_REQUEST => Some(Request::Close),
                RELOAD_REQUEST => Some(Request::Reload),
                MINIMIZE_REQUEST => Some(Request::Minimize),
                _ => None,
            };
            if let Some(request) = request {
                on_request(request);
            }
            unsafe { DispatchMessageW(&raw const message) };
        }
    });
}

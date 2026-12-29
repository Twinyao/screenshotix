use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, DefWindowProcW, DestroyWindow, EVENT_OBJECT_DESTROY, EVENT_OBJECT_UNCLOAKED,
    EVENT_SYSTEM_FOREGROUND, GetWindowThreadProcessId, KillTimer, OBJID_WINDOW, PostMessageW,
    SetTimer, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_DISPLAYCHANGE, WM_HOTKEY,
    WM_TIMER,
};

use crate::geometry::Point;
use crate::win::{self, EventHook};

const CONTROL_CLASS: &str = "ScreenshotixRecorderControl";
const TIMER_ID: usize = 1;
pub const NOTICE_MESSAGE: u32 = WM_APP + 1;
const WINDOW_MESSAGE: u32 = WM_APP + 2;
pub const FOREGROUND_MESSAGE: u32 = WM_APP + 3;
const MONITORS_MESSAGE: u32 = WM_APP + 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Press(Point),
    Move(Point),
    Leave,
    Release,
    Escape,
    Tick,
    Notice,
    MonitorsChanged,
    WindowChanged,
    ForegroundChanged,
}

thread_local! {
    static INPUTS: RefCell<VecDeque<Input>> = const { RefCell::new(VecDeque::new()) };
    static CONTROL: Cell<HWND> = const { Cell::new(null_mut()) };
    static FOLLOWED: Cell<HWND> = const { Cell::new(null_mut()) };
}

pub fn next_input() -> Option<Input> {
    INPUTS.with_borrow_mut(VecDeque::pop_front)
}

pub fn push_input(input: Input) {
    INPUTS.with_borrow_mut(|inputs| {
        let is_move = |input: &Input| matches!(input, Input::Move(_));
        if inputs.back().is_some_and(is_move) && is_move(&input) {
            inputs.pop_back();
        }
        inputs.push_back(input);
    });
}

pub fn notice_monitors() {
    unsafe { PostMessageW(CONTROL.get(), MONITORS_MESSAGE, 0, 0) };
}

pub fn hold_escape(window: HWND, is_wanted: bool) {
    if is_wanted {
        win::hold_escape(window);
    } else {
        win::release_escape(window);
    }
}

pub struct Control {
    pub window: HWND,
    period: Option<u32>,
    has_escape: bool,
    hold_escape: fn(HWND, bool),
}

impl Control {
    pub fn new(hold_escape: fn(HWND, bool)) -> io::Result<Self> {
        let window = win::create_hidden_window(CONTROL_CLASS, Some(control_procedure))?;
        CONTROL.set(window);
        Ok(Self {
            window,
            period: None,
            has_escape: false,
            hold_escape,
        })
    }

    pub fn tick_every(&mut self, period: Option<u32>) {
        if period == self.period {
            return;
        }
        self.period = period;
        if let Some(period) = period {
            unsafe { SetTimer(self.window, TIMER_ID, period, None) };
        } else {
            unsafe { KillTimer(self.window, TIMER_ID) };
        }
    }

    pub fn listen_to_escape(&mut self, is_wanted: bool) {
        if is_wanted != self.has_escape {
            self.has_escape = is_wanted;
            (self.hold_escape)(self.window, is_wanted);
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.listen_to_escape(false);
        self.tick_every(None);
        unsafe { DestroyWindow(self.window) };
        CONTROL.set(null_mut());
        INPUTS.with_borrow_mut(VecDeque::clear);
    }
}

pub fn hook_on_foreground() -> EventHook {
    hook_on((EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (0, 0))
}

pub fn hook_on_window(window: isize) -> Option<EventHook> {
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(window as HWND, &raw mut process) };
    FOLLOWED.set(window as HWND);
    let events = (EVENT_OBJECT_DESTROY, EVENT_OBJECT_UNCLOAKED);
    (thread != 0).then(|| hook_on(events, (process, thread)))
}

fn hook_on(events: (u32, u32), source: (u32, u32)) -> EventHook {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    EventHook::new(events, source, flags, Some(notice_event))
}

unsafe extern "system" fn notice_event(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    let is_whole = object == OBJID_WINDOW && child == CHILDID_SELF as i32;
    let message = match event {
        EVENT_SYSTEM_FOREGROUND => FOREGROUND_MESSAGE,
        _ if is_whole && window == FOLLOWED.get() => WINDOW_MESSAGE,
        _ => return,
    };
    unsafe { PostMessageW(CONTROL.get(), message, 0, 0) };
}

unsafe extern "system" fn control_procedure(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    let input = match message {
        WM_HOTKEY => Input::Escape,
        WM_TIMER => Input::Tick,
        NOTICE_MESSAGE => Input::Notice,
        WINDOW_MESSAGE => Input::WindowChanged,
        FOREGROUND_MESSAGE => Input::ForegroundChanged,
        MONITORS_MESSAGE => Input::MonitorsChanged,
        WM_DISPLAYCHANGE => {
            notice_monitors();
            return 0;
        }
        _ => return unsafe { DefWindowProcW(window, message, first, second) },
    };
    push_input(input);
    0
}

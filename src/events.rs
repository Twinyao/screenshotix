use std::cell::RefCell;
use std::collections::VecDeque;

use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_NULL};

use crate::pages::Page;
use crate::recording::Subject;
use crate::recording::messages::News;
use crate::recording::timeline::Moment;
use crate::settings::Mode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Hotkey(Moment),
    Menu,
    Window,
}

impl Source {
    pub fn moment(self) -> Moment {
        match self {
            Self::Hotkey(pressed) => pressed,
            Self::Menu | Self::Window => Moment::now(),
        }
    }
}

#[derive(Clone)]
pub enum Event {
    ShotRequested(Mode, Source),
    ShotFinished,
    RecordingRequested(Subject, Source),
    PauseRequested(Source),
    StopRequested,
    NewsHeard(News),
    RecorderGone,
    MenuRequested(POINT),
    PageRequested(Page),
    QuietSwitched,
    NotificationClicked,
    TaskbarCreated,
    SettingsChanged,
    HotkeysPaused,
    TimerElapsed(usize),
    QuitRequested,
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
}

pub fn push(event: Event) {
    if matches!(event, Event::MenuRequested(_)) {
        forget_menu_requests();
    }
    QUEUE.with_borrow_mut(|queue| queue.push_back(event));
    unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_NULL, 0, 0) };
}

pub fn forget_menu_requests() {
    QUEUE.with_borrow_mut(|queue| {
        queue.retain(|event| !matches!(event, Event::MenuRequested(_)));
    });
}

pub fn pop() -> Option<Event> {
    QUEUE.with_borrow_mut(VecDeque::pop_front)
}

#[cfg(test)]
mod tests {
    use std::ptr::null_mut;

    use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW};

    use super::*;

    #[test]
    fn repeated_clicks_ask_for_one_menu_and_wake_the_loop() {
        for x in 0..5 {
            push(Event::MenuRequested(POINT { x, y: 0 }));
        }
        push(Event::QuitRequested);
        let mut message = MSG::default();
        let is_awake = unsafe { PeekMessageW(&raw mut message, null_mut(), 0, 0, PM_REMOVE) };
        assert_ne!(is_awake, 0);
        assert!(matches!(pop(), Some(Event::MenuRequested(point)) if point.x == 4));
        assert!(matches!(pop(), Some(Event::QuitRequested)));
        assert!(pop().is_none());
    }
}

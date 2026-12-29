use std::cell::Cell;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_MINIMIZESTART, GetSystemMetrics, GetWindowRect, IsIconic, SM_CXMINIMIZED,
    SM_CYMINIMIZED, WINEVENT_OUTOFCONTEXT,
};

use super::watch::CHECK_PERIOD;
use crate::desktop;
use crate::geometry::Bounds;
use crate::win::{EventHook, bounds_of};

const LONGEST_RESTORE: Duration = CHECK_PERIOD.saturating_mul(4);

#[derive(Clone, Copy)]
struct Sight {
    time: Instant,
    place: Bounds,
}

thread_local! {
    static WATCHED: Cell<isize> = const { Cell::new(0) };
    static LATEST: Cell<Option<Sight>> = const { Cell::new(None) };
}

pub fn is_minimized(window: isize) -> bool {
    let place = place_of(window);
    unsafe {
        let small = (
            GetSystemMetrics(SM_CXMINIMIZED),
            GetSystemMetrics(SM_CYMINIMIZED),
        );
        IsIconic(window as HWND) != 0 || (place.width, place.height) == small
    }
}

pub struct Minimizing {
    window: isize,
    _hook: EventHook,
}

impl Minimizing {
    pub fn of(window: isize) -> Self {
        WATCHED.set(window);
        let event = EVENT_SYSTEM_MINIMIZESTART;
        let hook = EventHook::new((event, event), (0, 0), WINEVENT_OUTOFCONTEXT, Some(tell));
        Self {
            window,
            _hook: hook,
        }
    }

    pub fn note(&self) {
        note(self.window);
    }

    pub fn is_true_size(&self, content: &Bounds) -> bool {
        self.note();
        let restore = LATEST
            .get()
            .filter(|sight| sight.time.elapsed() < LONGEST_RESTORE);
        restore.is_none_or(|sight| {
            place_of(self.window) != sight.place && is_size_of(self.window, content)
        })
    }
}

fn note(window: isize) {
    if is_minimized(window) {
        LATEST.set(Some(Sight {
            time: Instant::now(),
            place: place_of(window),
        }));
    }
}

fn place_of(window: isize) -> Bounds {
    let mut place = RECT::default();
    unsafe { GetWindowRect(window as HWND, &raw mut place) };
    bounds_of(&place)
}

fn is_size_of(window: isize, content: &Bounds) -> bool {
    desktop::frame(window as HWND)
        .is_none_or(|frame| (frame.width, frame.height) == (content.width, content.height))
}

unsafe extern "system" fn tell(
    _: HWINEVENTHOOK,
    _: u32,
    window: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if window as isize == WATCHED.get() {
        note(window as isize);
    }
}

#[cfg(test)]
mod tests {
    use std::ptr::null_mut;
    use std::thread;

    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, DestroyWindow, MoveWindow, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE,
        ShowWindow, WS_EX_NOACTIVATE,
    };

    use super::super::compositor::pump_messages;
    use super::*;
    use crate::win;

    const LONGEST_DELIVERY: Duration = Duration::from_secs(5);

    fn new_window(x: i32) -> HWND {
        let class = "ScreenshotixMinimizingTest";
        let place = Bounds::sized(x, 100, 300, 200);
        win::create_window(class, Some(DefWindowProcW), WS_EX_NOACTIVATE, &place).unwrap()
    }

    fn show(window: HWND, how: i32) {
        unsafe { ShowWindow(window, how) };
    }

    fn told() -> Option<Sight> {
        let start = Instant::now();
        while LATEST.get().is_none() && start.elapsed() < LONGEST_DELIVERY {
            pump_messages();
            thread::sleep(Duration::from_millis(1));
        }
        LATEST.get()
    }

    fn frame_of(window: HWND) -> Bounds {
        desktop::frame(window).unwrap()
    }

    #[test]
    fn only_the_captured_window_is_noted_when_it_is_minimized() {
        win::on_hidden_desktop("ScreenshotixMinimizingTest", || {
            let [window, other] = [100, 500].map(new_window);
            let _minimizing = Minimizing::of(window as isize);
            for window in [window, other] {
                show(window, SW_SHOWNOACTIVATE);
            }
            show(other, SW_SHOWMINNOACTIVE);
            unsafe { tell(null_mut(), 0, other, 0, 0, 0, 0) };
            pump_messages();
            assert!(is_minimized(other as isize) && LATEST.get().is_none());
            show(window, SW_SHOWMINNOACTIVE);
            assert_eq!(told().unwrap().place, place_of(window as isize));
            for window in [window, other] {
                unsafe { DestroyWindow(window) };
            }
        });
    }

    #[test]
    fn size_of_the_minimized_window_is_refused_for_a_moment_after_the_restore() {
        win::on_hidden_desktop("ScreenshotixRestoreTest", || {
            let window = new_window(100);
            let minimizing = Minimizing::of(window as isize);
            show(window, SW_SHOWNOACTIVATE);
            let right = frame_of(window);
            show(window, SW_SHOWMINNOACTIVE);
            let small = frame_of(window);
            assert!(!minimizing.is_true_size(&small));

            show(window, SW_SHOWNOACTIVATE);
            assert!(!minimizing.is_true_size(&small));
            assert!(minimizing.is_true_size(&right));

            let noted = LATEST.get().unwrap();
            let time = noted.time.checked_sub(LONGEST_RESTORE).unwrap();
            LATEST.set(Some(Sight { time, ..noted }));
            assert!(minimizing.is_true_size(&small));
            unsafe { DestroyWindow(window) };
        });
    }

    #[test]
    fn window_counts_as_minimized_until_the_restore_gives_its_size_back() {
        win::on_hidden_desktop("ScreenshotixSlowRestoreTest", || {
            let window = new_window(100);
            let minimizing = Minimizing::of(window as isize);
            show(window, SW_SHOWMINNOACTIVE);
            let Bounds { width, height, .. } = place_of(window as isize);
            show(window, SW_SHOWNOACTIVATE);
            assert!(!is_minimized(window as isize));

            unsafe { MoveWindow(window, 100, 100, width, height, 0) };
            assert_eq!(unsafe { IsIconic(window) }, 0);
            assert!(is_minimized(window as isize));
            assert!(!minimizing.is_true_size(&frame_of(window)));
            unsafe { DestroyWindow(window) };
        });
    }
}

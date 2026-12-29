use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWINDOWATTRIBUTE, DwmGetWindowAttribute,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetWindowDisplayAffinity,
    GetWindowLongW, GetWindowRect, GetWindowTextW, IsIconic, IsWindowVisible,
    WDA_EXCLUDEFROMCAPTURE, WS_EX_TRANSPARENT,
};

use crate::capture;
use crate::geometry::{Area, Bounds};
use crate::texts::Texts;
use crate::win;

const LONGEST_TEXT: usize = 512;
const SHELL_CLASSES: [&str; 4] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

type ReadText = unsafe extern "system" fn(HWND, *mut u16, i32) -> i32;

pub struct Window {
    pub handle: isize,
    pub area: Area,
    pub title: String,
    pub is_active: bool,
}

pub fn windows(origin: &Bounds) -> Vec<Window> {
    let everything = capture::all_screens();
    let mut handles: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(collect), (&raw mut handles) as LPARAM) };
    let active = unsafe { GetForegroundWindow() };
    handles
        .into_iter()
        .filter(|handle| is_seen(*handle))
        .filter_map(|handle| {
            let bounds = frame(handle)?.common_with(&everything);
            (!bounds.is_empty()).then(|| Window {
                handle: handle as isize,
                area: bounds.relative_to(origin),
                title: text_of(handle, GetWindowTextW),
                is_active: handle == active,
            })
        })
        .collect()
}

pub fn title_in<'a>(windows: &'a [Window], area: &Area) -> &'a str {
    let titled = || windows.iter().filter(|window| !window.title.is_empty());
    titled()
        .take_while(|window| window.is_active || area.cut_to(&window.area) != *area)
        .find(|window| window.is_active && area.contains(window.area.center()))
        .or_else(|| titled().find(|window| window.area.contains(area.center())))
        .map_or(Texts::current().desktop, |window| &window.title)
}

pub fn is_seen(window: HWND) -> bool {
    let is_shown = unsafe { IsWindowVisible(window) != 0 && IsIconic(window) == 0 };
    let style = unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32;
    is_shown
        && style & WS_EX_TRANSPARENT == 0
        && attribute::<u32>(window, DWMWA_CLOAKED).unwrap_or_default() == 0
        && !is_excluded(window)
        && !SHELL_CLASSES.contains(&text_of(window, GetClassNameW).as_str())
}

fn is_excluded(window: HWND) -> bool {
    let mut affinity = 0;
    unsafe { GetWindowDisplayAffinity(window, &raw mut affinity) };
    affinity == WDA_EXCLUDEFROMCAPTURE
}

pub fn frame(window: HWND) -> Option<Bounds> {
    attribute(window, DWMWA_EXTENDED_FRAME_BOUNDS)
        .or_else(|| {
            let mut frame = RECT::default();
            let is_known = unsafe { GetWindowRect(window, &raw mut frame) } != 0;
            is_known.then_some(frame)
        })
        .map(|frame| win::bounds_of(&frame))
}

fn attribute<T: Default>(window: HWND, kind: DWMWINDOWATTRIBUTE) -> Option<T> {
    let mut value = T::default();
    let status = unsafe {
        DwmGetWindowAttribute(
            window,
            kind as u32,
            (&raw mut value).cast(),
            size_of::<T>() as u32,
        )
    };
    (status >= 0).then_some(value)
}

fn text_of(window: HWND, read: ReadText) -> String {
    let mut buffer = [0; LONGEST_TEXT];
    unsafe { read(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    win::from_wide(&buffer)
}

unsafe extern "system" fn collect(window: HWND, windows: LPARAM) -> i32 {
    unsafe { &mut *(windows as *mut Vec<HWND>) }.push(window);
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shot_is_named_after_the_window_on_it() {
        let window = |title: &str, area, is_active| Window {
            handle: 0,
            area,
            title: title.to_owned(),
            is_active,
        };
        let windows = [
            window("", Area::sized(0.0, 0.0, 100.0, 100.0), false),
            window("Note", Area::sized(600.0, 400.0, 200.0, 200.0), false),
            window("Video", Area::sized(450.0, 450.0, 100.0, 100.0), false),
            window("Browser", Area::sized(0.0, 0.0, 1000.0, 1000.0), true),
            window("Mail", Area::sized(1000.0, 0.0, 1000.0, 1000.0), false),
        ];
        let desktop = Texts::current().desktop;
        for (area, expected) in [
            (Area::sized(10.0, 10.0, 50.0, 50.0), "Browser"),
            (Area::sized(610.0, 410.0, 100.0, 100.0), "Note"),
            (Area::sized(590.0, 390.0, 220.0, 220.0), "Note"),
            (Area::sized(460.0, 460.0, 80.0, 80.0), "Video"),
            (Area::sized(0.0, 0.0, 2000.0, 1000.0), "Browser"),
            (Area::sized(900.0, 0.0, 800.0, 800.0), "Mail"),
            (Area::sized(0.0, 1500.0, 10.0, 10.0), desktop),
        ] {
            assert_eq!(title_in(&windows, &area), expected);
        }
    }

    #[test]
    fn listed_windows_lie_on_the_screens() {
        let everything = capture::all_screens();
        let whole = everything.relative_to(&everything);
        let windows = windows(&everything);
        let lies_inside = |window: &Window| window.area.cut_to(&whole) == window.area;
        assert!(windows.iter().all(lies_inside));
        assert!(windows.iter().filter(|window| window.is_active).count() <= 1);
    }
}

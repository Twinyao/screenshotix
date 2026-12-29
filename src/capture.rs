use std::io;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW,
    HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetCursorPos, GetIconInfo,
    GetSystemMetrics, ICONINFO, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

use crate::geometry::Bounds;
use crate::layout::Screen;
use crate::picture::{PIXEL_BYTES, Picture};
use crate::win::{self, USUAL_DPI};

pub fn all_screens() -> Bounds {
    let metric = |index| unsafe { GetSystemMetrics(index) };
    Bounds {
        x: metric(SM_XVIRTUALSCREEN),
        y: metric(SM_YVIRTUALSCREEN),
        width: metric(SM_CXVIRTUALSCREEN),
        height: metric(SM_CYVIRTUALSCREEN),
    }
}

pub fn monitors() -> Vec<HMONITOR> {
    let mut monitors: Vec<HMONITOR> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            (&raw mut monitors) as LPARAM,
        )
    };
    monitors
}

pub fn screens(origin: &Bounds) -> Vec<Screen> {
    let mut screens: Vec<Screen> = monitors()
        .into_iter()
        .map(|monitor| Screen {
            area: monitor_bounds(monitor).relative_to(origin),
            scale: scale_of(monitor),
        })
        .collect();
    if screens.is_empty() {
        screens.push(Screen {
            area: origin.relative_to(origin),
            scale: 1.0,
        });
    }
    screens
}

pub fn screen_with_cursor() -> (Bounds, f32) {
    let monitor = unsafe { MonitorFromPoint(cursor(), MONITOR_DEFAULTTONEAREST) };
    (monitor_bounds(monitor), scale_of(monitor))
}

pub fn cursor() -> POINT {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&raw mut point) };
    point
}

pub fn grab(bounds: &Bounds, is_cursor_shown: bool) -> io::Result<Picture> {
    if bounds.is_empty() {
        return Err(io::Error::from_raw_os_error(ERROR_INVALID_PARAMETER as i32));
    }
    let format = picture_format(bounds.width, bounds.height);
    unsafe {
        let screen = GetDC(null_mut());
        let memory = CreateCompatibleDC(screen);
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(
            memory,
            &raw const format,
            DIB_RGB_COLORS,
            &raw mut pixels,
            null_mut(),
            0,
        );
        let previous = SelectObject(memory, bitmap);
        let is_copied = !bitmap.is_null()
            && BitBlt(
                memory,
                0,
                0,
                bounds.width,
                bounds.height,
                screen,
                bounds.x,
                bounds.y,
                SRCCOPY | CAPTUREBLT,
            ) != 0;
        let result = if is_copied {
            if is_cursor_shown {
                draw_cursor(memory, bounds);
            }
            GdiFlush();
            let length = bounds.width as usize * bounds.height as usize * PIXEL_BYTES;
            let copy = std::slice::from_raw_parts(pixels.cast::<u8>(), length).to_vec();
            Ok(Picture::new(
                bounds.width as u32,
                bounds.height as u32,
                copy,
            ))
        } else {
            Err(io::Error::last_os_error())
        };
        SelectObject(memory, previous);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(null_mut(), screen);
        result
    }
}

pub(crate) fn picture_format(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn draw_cursor(canvas: HDC, bounds: &Bounds) {
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    let mut icon = ICONINFO::default();
    unsafe {
        if GetCursorInfo(&raw mut info) == 0
            || info.flags & CURSOR_SHOWING == 0
            || GetIconInfo(info.hCursor, &raw mut icon) == 0
        {
            return;
        }
        DeleteObject(icon.hbmColor);
        DeleteObject(icon.hbmMask);
        DrawIconEx(
            canvas,
            info.ptScreenPos.x - icon.xHotspot as i32 - bounds.x,
            info.ptScreenPos.y - icon.yHotspot as i32 - bounds.y,
            info.hCursor,
            0,
            0,
            0,
            null_mut(),
            DI_NORMAL,
        );
    }
}

fn monitor_bounds(monitor: HMONITOR) -> Bounds {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(monitor, &raw mut info) };
    win::bounds_of(&info.rcMonitor)
}

pub fn scale_of(monitor: HMONITOR) -> f32 {
    let (mut x, mut y) = (0, 0);
    let status = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut x, &raw mut y) };
    if status < 0 || x == 0 {
        return 1.0;
    }
    x as f32 / USUAL_DPI
}

unsafe extern "system" fn collect(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    monitors: LPARAM,
) -> i32 {
    unsafe { &mut *(monitors as *mut Vec<HMONITOR>) }.push(monitor);
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grabs_every_screen_whole() {
        let everything = all_screens();
        let picture = grab(&everything, true).unwrap();
        assert_eq!(picture.width as i32, everything.width);
        assert_eq!(picture.height as i32, everything.height);
        for screen in screens(&everything) {
            assert_eq!(screen.area.cut_to(&picture.area()), screen.area);
            assert!(screen.scale >= 1.0);
        }
    }

    #[test]
    fn empty_place_is_an_error() {
        assert!(grab(&Bounds::default(), false).is_err());
    }
}

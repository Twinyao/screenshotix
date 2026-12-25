use eframe::NativeOptions;
use eframe::egui::ViewportBuilder;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::logo;

pub fn options(mut viewport: ViewportBuilder) -> NativeOptions {
    if let Some(icon) = logo::icon() {
        viewport = viewport.with_icon(icon);
    }
    NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    }
}

pub fn handle(frame: &eframe::Frame) -> Option<isize> {
    match frame.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

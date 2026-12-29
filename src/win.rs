use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::process;
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, HINSTANCE, HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_sys::Win32::UI::Accessibility::{
    HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent, WINEVENTPROC,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CS_DBLCLKS, CreateWindowExW, FindWindowW, IDYES,
    MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_SETFOREGROUND,
    MB_TOPMOST, MB_YESNO, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MessageBoxW, PostMessageW,
    RegisterClassExW, USER_DEFAULT_SCREEN_DPI, WINDOW_EX_STYLE, WNDCLASSEXW, WNDPROC,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::NAME;
use crate::geometry::Bounds;
use crate::texts::Texts;

pub const USUAL_DPI: f32 = USER_DEFAULT_SCREEN_DPI as f32;
const ESCAPE_HOTKEY_ID: i32 = 1;

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

pub fn from_wide(text: &[u16]) -> String {
    let end = text.iter().position(|unit| *unit == 0);
    String::from_utf16_lossy(&text[..end.unwrap_or(text.len())])
}

pub fn copy_text(text: &str, buffer: &mut [u16]) {
    let last = buffer.len() - 1;
    for (place, unit) in buffer[..last].iter_mut().zip(text.encode_utf16()) {
        *place = unit;
    }
}

pub const fn bounds_of(frame: &RECT) -> Bounds {
    Bounds {
        x: frame.left,
        y: frame.top,
        width: frame.right - frame.left,
        height: frame.bottom - frame.top,
    }
}

pub fn check(is_done: bool) -> io::Result<()> {
    if is_done {
        return Ok(());
    }
    Err(io::Error::last_os_error())
}

pub fn end_process(code: u8) -> ! {
    unsafe { TerminateProcess(GetCurrentProcess(), code.into()) };
    process::abort()
}

pub fn double_click_time() -> Duration {
    Duration::from_millis(unsafe { GetDoubleClickTime() }.into())
}

pub fn is_cancelled(error: &io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_CANCELLED as i32)
}

pub fn show_error(error: &io::Error) {
    show_error_over(null_mut(), error);
}

pub(crate) fn show_error_over(owner: HWND, error: &io::Error) {
    let text = Texts::current().failure(error);
    show_message(owner, &text, MB_ICONERROR | MB_TOPMOST);
}

pub fn ask(question: &str) -> bool {
    show_message(null_mut(), question, MB_ICONQUESTION | MB_YESNO) == IDYES
}

pub fn warn(message: &str) {
    show_message(null_mut(), message, MB_ICONWARNING | MB_TOPMOST);
}

pub fn tell(message: &str) {
    show_message(null_mut(), message, MB_ICONINFORMATION);
}

fn show_message(owner: HWND, text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let text = wide(text);
    let style = style | MB_SETFOREGROUND;
    unsafe { MessageBoxW(owner, text.as_ptr(), wide(NAME).as_ptr(), style) }
}

pub fn start_com() {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

pub fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(null()) }
}

pub fn find_window(class: &str) -> Option<HWND> {
    let window = unsafe { FindWindowW(wide(class).as_ptr(), null()) };
    (!window.is_null()).then_some(window)
}

pub fn post(class: &str, message: u32, detail: usize) -> bool {
    find_window(class).is_some_and(|window| unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
        PostMessageW(window, message, detail, 0) != 0
    })
}

pub fn set_attribute(window: isize, attribute: DWMWINDOWATTRIBUTE, value: impl Into<i32>) {
    let window = window as HWND;
    let value: i32 = value.into();
    let size = size_of_val(&value) as u32;
    unsafe { DwmSetWindowAttribute(window, attribute as u32, (&raw const value).cast(), size) };
}

pub(crate) fn hold_escape(window: HWND) {
    unsafe { RegisterHotKey(window, ESCAPE_HOTKEY_ID, MOD_NOREPEAT, VK_ESCAPE.into()) };
}

pub(crate) fn release_escape(window: HWND) {
    unsafe { UnregisterHotKey(window, ESCAPE_HOTKEY_ID) };
}

pub fn create_hidden_window(class: &str, procedure: WNDPROC) -> io::Result<HWND> {
    create_window(class, procedure, WS_EX_TOOLWINDOW, &Bounds::default())
}

pub fn create_window(
    class: &str,
    procedure: WNDPROC,
    style: WINDOW_EX_STYLE,
    bounds: &Bounds,
) -> io::Result<HWND> {
    let name = wide(class);
    let description = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: procedure,
        hInstance: instance(),
        lpszClassName: name.as_ptr(),
        ..Default::default()
    };
    unsafe { RegisterClassExW(&raw const description) };
    let window = unsafe {
        CreateWindowExW(
            style,
            name.as_ptr(),
            name.as_ptr(),
            WS_POPUP,
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height,
            null_mut(),
            null_mut(),
            instance(),
            null(),
        )
    };
    check(!window.is_null()).map(|()| window)
}

pub struct EventHook(HWINEVENTHOOK);

impl EventHook {
    pub fn new(
        (first, last): (u32, u32),
        (process, thread): (u32, u32),
        flags: u32,
        listen: WINEVENTPROC,
    ) -> Self {
        Self(unsafe { SetWinEventHook(first, last, null_mut(), listen, process, thread, flags) })
    }
}

impl Drop for EventHook {
    fn drop(&mut self) {
        unsafe { UnhookWinEvent(self.0) };
    }
}

#[cfg(test)]
pub fn on_hidden_desktop(name: &str, check: fn()) {
    use windows_sys::Win32::Foundation::GENERIC_ALL;
    use windows_sys::Win32::System::StationsAndDesktops::{CreateDesktopW, SetThreadDesktop};

    let name = wide(name);
    std::thread::spawn(move || {
        let desktop =
            unsafe { CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null()) };
        assert_ne!(unsafe { SetThreadDesktop(desktop) }, 0);
        check();
    })
    .join()
    .unwrap();
}

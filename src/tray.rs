mod mark;

use std::ptr::null;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICON_VERSION_4,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetSystemMetrics, HICON, IMAGE_ICON,
    LR_DEFAULTCOLOR, LoadImageW, MF_CHECKED, MF_SEPARATOR, MF_STRING, PostMessageW, SM_CXICON,
    SM_CXSMICON, SetForegroundWindow, SetMenuDefaultItem, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_CONTEXTMENU, WM_NULL,
};

use crate::NAME;
use crate::events::Event;
use crate::pages::Page;
use crate::win::{copy_text, instance, wide};

const ICON_ID: u32 = 1;
const ICON_RESOURCE: usize = 1;
const SELECTED_BY_KEY: u32 = NIN_SELECT + 1;
const PREFERRED_APP_MODE_ORDINAL: usize = 135;
const ALLOW_DARK: i32 = 1;

pub enum Item {
    Main(String, Event),
    Action(String, Event),
    Switch(String, bool, Event),
    Separator,
}

pub struct Tray {
    window: HWND,
    message: u32,
    small_icon: HICON,
    marked_icon: HICON,
    large_icon: HICON,
    is_marked: bool,
}

impl Tray {
    pub fn new(window: HWND, message: u32) -> Self {
        allow_dark_menus();
        let small_icon = load_icon(unsafe { GetSystemMetrics(SM_CXSMICON) });
        Self {
            window,
            message,
            small_icon,
            marked_icon: mark::marked(small_icon),
            large_icon: load_icon(unsafe { GetSystemMetrics(SM_CXICON) } * 2),
            is_marked: false,
        }
    }

    pub fn show(&self) -> bool {
        let mut data = self.data();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = self.message;
        data.hIcon = self.icon();
        copy_text(NAME, &mut data.szTip);
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        unsafe {
            (Shell_NotifyIconW(NIM_ADD, &raw const data) != 0
                || Shell_NotifyIconW(NIM_MODIFY, &raw const data) != 0)
                && Shell_NotifyIconW(NIM_SETVERSION, &raw const data) != 0
        }
    }

    pub fn hide(&self) {
        let data = self.data();
        unsafe { Shell_NotifyIconW(NIM_DELETE, &raw const data) };
    }

    pub fn mark(&mut self, is_marked: bool) {
        if self.is_marked == is_marked {
            return;
        }
        self.is_marked = is_marked;
        let mut data = self.data();
        data.uFlags = NIF_ICON;
        data.hIcon = self.icon();
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const data) };
    }

    const fn icon(&self) -> HICON {
        if self.is_marked && !self.marked_icon.is_null() {
            self.marked_icon
        } else {
            self.small_icon
        }
    }

    pub fn notify(&self, title: &str, text: &str) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        data.hBalloonIcon = self.large_icon;
        copy_text(title, &mut data.szInfoTitle);
        copy_text(text, &mut data.szInfo);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const data) };
    }

    pub fn choose(&self, point: POINT, items: &[Item]) -> Option<Event> {
        let menu = unsafe { CreatePopupMenu() };
        for (index, item) in items.iter().enumerate() {
            let (flags, title) = match item {
                Item::Main(title, _) | Item::Action(title, _) | Item::Switch(title, false, _) => {
                    (MF_STRING, wide(title))
                }
                Item::Switch(title, true, _) => (MF_STRING | MF_CHECKED, wide(title)),
                Item::Separator => (MF_SEPARATOR, wide("")),
            };
            unsafe { AppendMenuW(menu, flags, index + 1, title.as_ptr()) };
            if matches!(item, Item::Main(..)) {
                unsafe { SetMenuDefaultItem(menu, index as u32 + 1, 0) };
            }
        }
        let chosen = unsafe {
            SetForegroundWindow(self.window);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                self.window,
                null(),
            );
            PostMessageW(self.window, WM_NULL, 0, 0);
            DestroyMenu(menu);
            chosen
        };
        let index = usize::try_from(chosen).ok()?.checked_sub(1)?;
        match items.get(index)? {
            Item::Main(_, event) | Item::Action(_, event) | Item::Switch(_, _, event) => {
                Some(event.clone())
            }
            Item::Separator => None,
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: ICON_ID,
            ..Default::default()
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.small_icon);
            DestroyIcon(self.marked_icon);
            DestroyIcon(self.large_icon);
        }
    }
}

pub fn event(position: WPARAM, details: LPARAM) -> Option<Event> {
    match (details as usize & 0xFFFF) as u32 {
        WM_CONTEXTMENU => Some(Event::MenuRequested(point(position))),
        NIN_SELECT | SELECTED_BY_KEY => Some(Event::PageRequested(Page::Capture)),
        NIN_BALLOONUSERCLICK => Some(Event::NotificationClicked),
        _ => None,
    }
}

fn point(packed: WPARAM) -> POINT {
    POINT {
        x: i32::from(packed as i16),
        y: i32::from((packed >> 16) as i16),
    }
}

fn load_icon(size: i32) -> HICON {
    unsafe {
        LoadImageW(
            instance(),
            ICON_RESOURCE as *const u16,
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        )
    }
}

fn allow_dark_menus() {
    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    unsafe {
        let library = LoadLibraryW(wide("uxtheme.dll").as_ptr());
        if library.is_null() {
            return;
        }
        if let Some(set_mode) = GetProcAddress(library, PREFERRED_APP_MODE_ORDINAL as *const u8) {
            let set_mode: SetPreferredAppMode = std::mem::transmute(set_mode);
            set_mode(ALLOW_DARK);
        }
    }
}

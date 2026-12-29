use std::cell::Cell;
use std::io;
use std::ptr::null_mut;

use windows_core::Result;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DWMWA_TRANSITIONS_FORCEDISABLED;
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CombineRgn, CreateRectRgn, CreateSolidBrush, DeleteObject, FillRect, HDC,
    RGN_OR, SetWindowRgn,
};
use windows_sys::Win32::System::Shutdown::ShutdownBlockReasonCreate;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetClientRect, HWND_TOPMOST, MA_NOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowPos,
    WDA_EXCLUDEFROMCAPTURE, WINDOW_EX_STYLE, WM_CAPTURECHANGED, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_SETCURSOR, WNDPROC, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use super::board::{Kind, Placed, Scene};
use super::control::{Input, notice_monitors, push_input};
use super::glass::{Devices, Glass};
use super::placing::Monitor;
use super::region;
use super::veil::{Corners, Veil};
use crate::canvas::Graphics;
use crate::color::Color;
use crate::editor::Pointer;
use crate::geometry::{Area, Bounds, Point};
use crate::texts::Texts;
use crate::{overlay, win};

pub const PANE_CLASS: &str = "ScreenshotixRecorderPane";
pub const FRAME_CLASS: &str = "ScreenshotixRecorderFrame";

thread_local! {
    static UNDER_CURSOR: Cell<HWND> = const { Cell::new(null_mut()) };
}

pub struct Pane {
    pub window: HWND,
}

impl Pane {
    pub fn new(style: WINDOW_EX_STYLE, bounds: &Bounds) -> io::Result<Self> {
        Self::of_class(PANE_CLASS, Some(pane_procedure), style, bounds)
    }

    fn of_class(
        class: &str,
        procedure: WNDPROC,
        style: WINDOW_EX_STYLE,
        bounds: &Bounds,
    ) -> io::Result<Self> {
        let style = style | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = win::create_window(class, procedure, style, bounds)?;
        let pane = Self { window };
        win::set_attribute(window as isize, DWMWA_TRANSITIONS_FORCEDISABLED, true);
        let is_excluded = unsafe { SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) } != 0;
        win::check(is_excluded).map(|()| pane)
    }

    pub fn place(&self, bounds: &Bounds) {
        let Bounds {
            x,
            y,
            width,
            height,
        } = *bounds;
        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
        unsafe { SetWindowPos(self.window, null_mut(), x, y, width, height, flags) };
    }

    fn ask_the_session_to_wait(&self) {
        let reason = win::wide(Texts::current().recording.in_progress);
        unsafe { ShutdownBlockReasonCreate(self.window, reason.as_ptr()) };
    }

    pub fn raise(&self) {
        let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        unsafe { SetWindowPos(self.window, HWND_TOPMOST, 0, 0, 0, 0, flags) };
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

struct Frame {
    pane: Pane,
    corners: Corners,
}

impl Frame {
    fn new(corners: Corners) -> io::Result<Self> {
        let bounds = region::bounds(&corners.outer);
        let pane = Pane::of_class(FRAME_CLASS, Some(frame_procedure), 0, &bounds)?;
        cut(&pane, &corners);
        pane.raise();
        Ok(Self { pane, corners })
    }

    fn change(&mut self, corners: Corners) {
        if corners == self.corners {
            return;
        }
        self.pane.place(&region::bounds(&corners.outer));
        cut(&self.pane, &corners);
        self.corners = corners;
    }
}

fn cut(pane: &Pane, corners: &Corners) {
    let origin = Point::default() - Point::new(corners.outer.left, corners.outer.top);
    unsafe {
        let whole = CreateRectRgn(0, 0, 0, 0);
        for bar in corners.bars() {
            let bar = bar.moved(origin);
            let piece = CreateRectRgn(
                bar.left as i32,
                bar.top as i32,
                bar.right as i32,
                bar.bottom as i32,
            );
            CombineRgn(whole, whole, piece, RGN_OR);
            DeleteObject(piece);
        }
        SetWindowRgn(pane.window, whole, 1);
    }
}

struct Curtain<'a> {
    glass: Glass<'a>,
    screen: Area,
    veil: Veil,
    sheets: Vec<Placed>,
}

struct Card<'a> {
    glass: Glass<'a>,
    placed: Placed,
}

pub struct Panes<'a> {
    devices: Devices<'a>,
    curtains: Vec<Curtain<'a>>,
    frame: Option<Frame>,
    cards: Vec<Card<'a>>,
}

impl<'a> Panes<'a> {
    pub fn new(graphics: &'a Graphics) -> Result<Self> {
        Ok(Self {
            devices: Devices::new(graphics)?,
            curtains: Vec::new(),
            frame: None,
            cards: Vec::new(),
        })
    }

    pub fn show(&mut self, scene: &Scene, monitors: &[Monitor]) -> Result<()> {
        if let Some(veil) = &scene.veil {
            self.show_curtains(veil, &scene.sheets, monitors)?;
            self.frame = None;
            self.cards.clear();
            return Ok(());
        }
        match (&mut self.frame, scene.corners) {
            (Some(frame), Some(corners)) => frame.change(corners),
            (frame, corners) => *frame = corners.map(Frame::new).transpose()?,
        }
        self.show_cards(&scene.sheets)?;
        self.curtains.clear();
        Ok(())
    }

    pub fn raise(&self) {
        let frame = self.frame.iter().map(|frame| &frame.pane);
        let cards = self.cards.iter().map(|card| &card.glass.pane);
        frame.chain(cards).for_each(Pane::raise);
    }

    fn show_curtains(
        &mut self,
        veil: &Veil,
        sheets: &[Placed],
        monitors: &[Monitor],
    ) -> Result<()> {
        let screens = || monitors.iter().map(|monitor| monitor.area);
        if !screens().eq(self.curtains.iter().map(|curtain| curtain.screen)) {
            self.curtains.clear();
        }
        let is_new = self.curtains.is_empty();
        for (index, screen) in screens().enumerate() {
            let veil = veil.seen_on(&screen);
            let sheets: Vec<Placed> = sheets
                .iter()
                .filter(|placed| placed.place.overlaps(&screen))
                .cloned()
                .collect();
            if is_new {
                let glass = Glass::new(&self.devices, &screen)?;
                glass.draw(&screen, Some(&veil), &sheets)?;
                glass.pane.raise();
                self.curtains.push(Curtain {
                    glass,
                    screen,
                    veil,
                    sheets,
                });
                continue;
            }
            let curtain = &mut self.curtains[index];
            if curtain.veil != veil || curtain.sheets != sheets {
                curtain.glass.draw(&screen, Some(&veil), &sheets)?;
                curtain.veil = veil;
                curtain.sheets = sheets;
            }
        }
        Ok(())
    }

    fn show_cards(&mut self, sheets: &[Placed]) -> Result<()> {
        let is_wanted = |kind: Kind| sheets.iter().any(|placed| placed.kind == kind);
        self.cards.retain(|card| is_wanted(card.placed.kind));
        for placed in sheets {
            let known = self
                .cards
                .iter_mut()
                .find(|card| card.placed.kind == placed.kind);
            let Some(card) = known else {
                let glass = Glass::new(&self.devices, &placed.place)?;
                glass.draw(&placed.place, None, std::slice::from_ref(placed))?;
                glass.pane.raise();
                if placed.kind == Kind::Film {
                    glass.pane.ask_the_session_to_wait();
                }
                let placed = placed.clone();
                self.cards.push(Card { glass, placed });
                continue;
            };
            if card.placed == *placed {
                continue;
            }
            if card.placed.place != placed.place {
                card.glass.place(&placed.place)?;
            }
            let is_redrawn = card.placed.sheet != placed.sheet
                || card.placed.scale != placed.scale
                || card.placed.place.width() != placed.place.width();
            if is_redrawn {
                card.glass
                    .draw(&placed.place, None, std::slice::from_ref(placed))?;
            }
            card.placed = placed.clone();
        }
        Ok(())
    }
}

fn on_screen(window: HWND, packed: LPARAM) -> Point {
    let mut point = POINT {
        x: i32::from(packed as i16),
        y: i32::from((packed >> 16) as i16),
    };
    unsafe { ClientToScreen(window, &raw mut point) };
    Point::new(point.x as f32, point.y as f32)
}

unsafe extern "system" fn pane_procedure(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    let input = match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            unsafe { SetCapture(window) };
            Input::Press(on_screen(window, second))
        }
        WM_MOUSEMOVE => {
            UNDER_CURSOR.set(window);
            watch_leaving(window);
            Input::Move(on_screen(window, second))
        }
        WM_LBUTTONUP => {
            unsafe { ReleaseCapture() };
            Input::Release
        }
        WM_CAPTURECHANGED => Input::Release,
        WM_MOUSELEAVE | WM_DESTROY if window == UNDER_CURSOR.get() => Input::Leave,
        WM_DPICHANGED => {
            notice_monitors();
            return 0;
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND | WM_SETCURSOR => return 1,
        _ => return unsafe { DefWindowProcW(window, message, first, second) },
    };
    push_input(input);
    0
}

fn watch_leaving(window: HWND) {
    let mut request = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        dwHoverTime: 0,
    };
    unsafe { TrackMouseEvent(&raw mut request) };
}

unsafe extern "system" fn frame_procedure(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    match message {
        WM_ERASEBKGND => {
            fill_red(window, first as HDC);
            1
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_SETCURSOR => {
            overlay::show_pointer(Pointer::Arrow);
            1
        }
        WM_DPICHANGED => {
            notice_monitors();
            0
        }
        _ => unsafe { DefWindowProcW(window, message, first, second) },
    }
}

fn fill_red(window: HWND, canvas: HDC) {
    let [red, green, blue] = Color::RED.channels();
    let color = u32::from_le_bytes([red, green, blue, 0]);
    let mut area = RECT::default();
    unsafe {
        GetClientRect(window, &raw mut area);
        let brush = CreateSolidBrush(color);
        FillRect(canvas, &raw const area, brush);
        DeleteObject(brush);
    }
}

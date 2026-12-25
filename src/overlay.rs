use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::ptr::{null, null_mut};

use windows_core::Result;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DWMWA_TRANSITIONS_FORCEDISABLED;
use windows_sys::Win32::Graphics::Gdi::ValidateRect;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MOD_NOREPEAT, RegisterHotKey, ReleaseCapture, SetCapture, UnregisterHotKey,
    VK_BACK, VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE, VK_HOME, VK_LBUTTON, VK_LEFT, VK_MENU,
    VK_RETURN, VK_RIGHT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowRect, HWND_TOPMOST,
    IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE,
    IDC_SIZEWE, KF_REPEAT, LoadCursorW, MSG, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage,
    WHEEL_DELTA, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_HOTKEY,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use crate::canvas::{Canvas, Graphics};
use crate::editor::{Command, Editor, Key, Pointer, Purpose};
use crate::geometry::{Bounds, Point};
use crate::layout::{Panels, TextWidths};
use crate::painter::{self, Images};
use crate::{capture, clipboard, printing, win};

const WINDOW_CLASS: &str = "ScreenshotixOverlay";
const ESCAPE_HOTKEY_ID: i32 = 1;

#[derive(Clone, Debug, PartialEq)]
enum Input {
    Press { point: Point, is_double: bool },
    PressMiddle(Point),
    Move(Point),
    Release,
    Wheel { steps: f32, point: Point },
    KeyDown(u16),
    Letter(u16),
    Paint,
    DisplayChanged,
    Close,
}

thread_local! {
    static INPUTS: RefCell<VecDeque<Input>> = const { RefCell::new(VecDeque::new()) };
}

pub fn run(editor: &mut Editor, bounds: &Bounds) -> Result<(Command, OverlayWindow)> {
    let graphics = Graphics::new()?;
    let window = OverlayWindow::new(bounds, editor.purpose)?;
    let mut session = Session {
        window: window.0,
        graphics: &graphics,
        widths: TextWidths::new(&graphics)?,
        bounds: *bounds,
        first_half: None,
        is_changed: true,
    };
    let mut surface = session.surface(editor)?;
    window.show(editor.purpose);
    session.point_at(editor, cursor_in(bounds));
    let mut message = MSG::default();
    loop {
        while let Some(input) = INPUTS.with_borrow_mut(VecDeque::pop_front) {
            if let Some(command) = session.handle(editor, input) {
                return Ok((command, window));
            }
        }
        if session.is_changed {
            session.is_changed = false;
            if session.paint(editor, &mut surface).is_err() {
                surface = session.surface(editor)?;
                session.paint(editor, &mut surface)?;
            }
        }
        if unsafe { GetMessageW(&raw mut message, null_mut(), 0, 0) } <= 0 {
            return Ok((Command::Close, window));
        }
        unsafe {
            TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    }
}

pub struct OverlayWindow(HWND);

impl OverlayWindow {
    fn new(bounds: &Bounds, purpose: Purpose) -> io::Result<Self> {
        let focus = match purpose {
            Purpose::Edit => 0,
            Purpose::Pick => WS_EX_NOACTIVATE,
        };
        let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | focus;
        let window = win::create_window(WINDOW_CLASS, Some(procedure), style, bounds)?;
        win::set_attribute(window as isize, DWMWA_TRANSITIONS_FORCEDISABLED, true);
        Ok(Self(window))
    }

    fn show(&self, purpose: Purpose) {
        match purpose {
            Purpose::Edit => unsafe {
                ShowWindow(self.0, SW_SHOW);
                SetForegroundWindow(self.0);
            },
            Purpose::Pick => unsafe {
                RegisterHotKey(self.0, ESCAPE_HOTKEY_ID, MOD_NOREPEAT, VK_ESCAPE.into());
                let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
                SetWindowPos(self.0, HWND_TOPMOST, 0, 0, 0, 0, flags);
            },
        }
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        unsafe {
            UnregisterHotKey(self.0, ESCAPE_HOTKEY_ID);
            DestroyWindow(self.0);
        }
        INPUTS.with_borrow_mut(VecDeque::clear);
    }
}

struct Session<'a> {
    window: HWND,
    graphics: &'a Graphics,
    widths: TextWidths,
    bounds: Bounds,
    first_half: Option<u16>,
    is_changed: bool,
}

struct Surface<'a> {
    canvas: Canvas<'a>,
    images: Images,
}

impl<'a> Session<'a> {
    fn surface(&self, editor: &Editor) -> Result<Surface<'a>> {
        let window = windows::Win32::Foundation::HWND(self.window);
        let canvas = self.graphics.window_canvas(
            window,
            self.bounds.width as u32,
            self.bounds.height as u32,
        )?;
        let images = Images::new(&canvas, &editor.picture)?;
        Ok(Surface { canvas, images })
    }

    fn paint(&mut self, editor: &mut Editor, surface: &mut Surface<'_>) -> Result<()> {
        let panels = self.panels(editor);
        let Surface { canvas, images } = surface;
        canvas.begin();
        let drawn = painter::draw(canvas, images, editor, panels.as_ref());
        canvas.end().and(drawn)
    }

    fn panels(&mut self, editor: &mut Editor) -> Option<Panels> {
        self.widths.measure(self.graphics, editor).ok()?;
        editor.panels(&self.widths)
    }

    fn handle(&mut self, editor: &mut Editor, input: Input) -> Option<Command> {
        self.is_changed |= !matches!(input, Input::Move(_) | Input::KeyDown(_) | Input::Letter(_));
        match input {
            Input::Press { point, is_double } => {
                unsafe { SetCapture(self.window) };
                let panels = self.panels(editor);
                let press = if is_double {
                    Editor::press_twice
                } else {
                    Editor::press
                };
                let command = press(editor, point, panels.as_ref())?;
                self.finish(editor, command)
            }
            Input::PressMiddle(point) if !editor.is_dragging() => {
                unsafe { SetCapture(self.window) };
                editor.press_middle(point);
                None
            }
            Input::Move(point) => {
                self.point_at(editor, point);
                None
            }
            Input::Release => {
                let command = editor.release();
                unsafe { ReleaseCapture() };
                command
            }
            Input::Wheel { steps, point } => {
                editor.turn_wheel(steps, point, is_held(VK_CONTROL));
                None
            }
            Input::KeyDown(code) => {
                let key = key_of(code)?;
                self.is_changed = true;
                let command = editor.press_key(key)?;
                self.finish(editor, command)
            }
            Input::Letter(unit) => {
                let text = self.letter(unit)?;
                if editor.is_typing() {
                    self.is_changed = true;
                    editor.press_key(Key::Insert(text));
                }
                None
            }
            Input::PressMiddle(_) | Input::Paint => None,
            Input::DisplayChanged => {
                let is_same = capture::all_screens() == self.bounds;
                (!is_same && editor.selection.is_none()).then_some(Command::Close)
            }
            Input::Close => Some(Command::Close),
        }
    }

    fn point_at(&mut self, editor: &mut Editor, point: Point) {
        let panels = editor.panels(&self.widths);
        let hovered = editor.hovered;
        editor.drag_to(point, panels.as_ref());
        self.is_changed |= editor.is_dragging() || editor.hovered != hovered;
        show_pointer(editor.pointer(point, panels.as_ref()));
    }

    fn finish(&mut self, editor: &Editor, command: Command) -> Option<Command> {
        if command != Command::Print {
            return Some(command);
        }
        let area = editor.selection?;
        let result = painter::render(self.graphics, editor, &area)
            .map_err(io::Error::other)
            .and_then(|picture| printing::print(self.window, &picture));
        if let Err(error) = &result
            && !win::is_cancelled(error)
        {
            win::show_error_over(self.window, error);
        }
        INPUTS.with_borrow_mut(VecDeque::clear);
        result.unwrap_or(false).then_some(Command::Close)
    }

    fn letter(&mut self, unit: u16) -> Option<String> {
        if char::from_u32(unit.into()).is_some_and(char::is_control) {
            return None;
        }
        let units = match self.first_half.take() {
            Some(first) => vec![first, unit],
            None => vec![unit],
        };
        let text = String::from_utf16(&units).ok();
        if text.is_none() {
            self.first_half = Some(unit);
        }
        text
    }
}

fn key_of(code: u16) -> Option<Key> {
    let is_command = is_held(VK_CONTROL) && !is_held(VK_MENU);
    match code {
        VK_ESCAPE => Some(Key::Escape),
        VK_RETURN => Some(Key::Enter),
        VK_BACK => Some(Key::Backspace),
        VK_DELETE => Some(Key::Delete),
        VK_LEFT => Some(Key::Left),
        VK_RIGHT => Some(Key::Right),
        VK_HOME => Some(Key::Home),
        VK_END => Some(Key::End),
        _ if !is_command => None,
        _ => match u8::try_from(code).ok()? {
            b'Z' => Some(Key::Undo),
            b'C' => Some(Key::Copy),
            b'S' => Some(Key::Save),
            b'P' => Some(Key::Print),
            b'V' => clipboard::read_text().map(Key::Insert),
            _ => None,
        },
    }
}

fn is_held(key: u16) -> bool {
    unsafe { GetKeyState(i32::from(key)) < 0 }
}

fn cursor_in(bounds: &Bounds) -> Point {
    let cursor = capture::cursor();
    Point::new((cursor.x - bounds.x) as f32, (cursor.y - bounds.y) as f32)
}

fn show_pointer(pointer: Pointer) {
    let cursor = match pointer {
        Pointer::Cross => IDC_CROSS,
        Pointer::Hand => IDC_HAND,
        Pointer::Move => IDC_SIZEALL,
        Pointer::Text => IDC_IBEAM,
        Pointer::DiagonalDown => IDC_SIZENWSE,
        Pointer::DiagonalUp => IDC_SIZENESW,
        Pointer::Horizontal => IDC_SIZEWE,
        Pointer::Vertical => IDC_SIZENS,
    };
    unsafe { SetCursor(LoadCursorW(null_mut(), cursor)) };
}

fn point(packed: LPARAM) -> Point {
    Point::new(f32::from(packed as i16), f32::from((packed >> 16) as i16))
}

const fn is_repeated(key: LPARAM) -> bool {
    (key >> 16) as u32 & KF_REPEAT != 0
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    let input = match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => Input::Press {
            point: point(second),
            is_double: message == WM_LBUTTONDBLCLK,
        },
        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => Input::PressMiddle(point(second)),
        WM_MOUSEMOVE => Input::Move(point(second)),
        WM_MBUTTONUP if is_held(VK_LBUTTON) => return 0,
        WM_LBUTTONUP | WM_MBUTTONUP | WM_CAPTURECHANGED => Input::Release,
        WM_MOUSEWHEEL => {
            let mut place = RECT::default();
            unsafe { GetWindowRect(window, &raw mut place) };
            Input::Wheel {
                steps: f32::from((first >> 16) as i16) / WHEEL_DELTA as f32,
                point: point(second).offset(-place.left as f32, -place.top as f32),
            }
        }
        WM_KEYDOWN if first as u16 == VK_ESCAPE && is_repeated(second) => return 0,
        WM_KEYDOWN => Input::KeyDown(first as u16),
        WM_HOTKEY => Input::KeyDown(VK_ESCAPE),
        WM_CHAR => Input::Letter(first as u16),
        WM_PAINT => {
            unsafe { ValidateRect(window, null()) };
            Input::Paint
        }
        WM_DISPLAYCHANGE => Input::DisplayChanged,
        WM_CLOSE => Input::Close,
        WM_ERASEBKGND | WM_SETCURSOR => return 1,
        _ => return unsafe { DefWindowProcW(window, message, first, second) },
    };
    INPUTS.with_borrow_mut(|inputs| inputs.push_back(input));
    0
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, SetActiveWindow};

    use super::*;
    use crate::editor::Purpose;
    use crate::geometry::Area;
    use crate::layout::{Button, Screen, Tool};
    use crate::picture::Picture;
    use crate::settings::Format;
    use crate::shapes::Shape;

    const BOUNDS: Bounds = Bounds {
        x: 10,
        y: 10,
        width: 800,
        height: 600,
    };

    fn editor(purpose: Purpose) -> Editor {
        let picture = Picture::new(800, 600, Vec::new());
        let screen = Screen {
            area: picture.area(),
            scale: 1.0,
        };
        Editor::for_screens(picture, vec![screen], purpose)
    }

    fn press(point: Point) -> Input {
        Input::Press {
            point,
            is_double: false,
        }
    }

    fn run_with(purpose: Purpose, inputs: Vec<Input>) -> (Editor, Command) {
        run_over(&BOUNDS, purpose, inputs)
    }

    fn run_over(bounds: &Bounds, purpose: Purpose, inputs: Vec<Input>) -> (Editor, Command) {
        let mut editor = editor(purpose);
        INPUTS.with_borrow_mut(|queue| queue.extend(inputs));
        let (command, _) = run(&mut editor, bounds).unwrap();
        (editor, command)
    }

    fn selecting() -> Vec<Input> {
        vec![
            press(Point::new(100.0, 100.0)),
            Input::Move(Point::new(600.0, 300.0)),
            Input::Release,
        ]
    }

    fn place_of(button: Button) -> Point {
        let mut editor = editor(Purpose::Edit);
        editor.selection = Some(Area::sized(100.0, 100.0, 500.0, 200.0));
        let graphics = Graphics::new().unwrap();
        let mut widths = TextWidths::new(&graphics).unwrap();
        widths.measure(&graphics, &mut editor).unwrap();
        let panels = editor.panels(&widths).unwrap();
        panels.area_of(button).unwrap().center()
    }

    #[test]
    fn typed_letters_and_escape_reach_the_editor() {
        win::on_hidden_desktop("ScreenshotixTypingTest", || {
            let mut inputs = selecting();
            inputs.extend([
                press(place_of(Button::Tool(Tool::Text))),
                Input::Release,
                press(Point::new(150.0, 150.0)),
                Input::Release,
                Input::KeyDown(b'A'.into()),
                Input::Letter(0x0416),
                Input::Letter(0xD83D),
                Input::Letter(0xDE00),
                Input::KeyDown(VK_BACK),
                Input::Letter(8),
                Input::Letter(0x7F),
                Input::KeyDown(VK_ESCAPE),
                Input::KeyDown(VK_ESCAPE),
            ]);
            let (editor, command) = run_with(Purpose::Edit, inputs);
            assert_eq!(command, Command::Close);
            assert_eq!(editor.tool, Tool::Text);
            assert!(
                matches!(&editor.shapes[..], [Shape::Text { text, .. }] if text == "Ж"),
                "{:?}",
                editor.shapes
            );
        });
    }

    #[test]
    fn save_button_ends_the_session() {
        win::on_hidden_desktop("ScreenshotixSaveTest", || {
            let mut inputs = selecting();
            inputs.extend([Input::DisplayChanged, press(place_of(Button::Save))]);
            let (_, command) = run_with(Purpose::Edit, inputs);
            assert_eq!(command, Command::Save(Format::Png));
        });
    }

    #[test]
    fn changed_screens_close_only_an_empty_editor() {
        win::on_hidden_desktop("ScreenshotixDisplayTest", || {
            let (_, command) = run_with(Purpose::Edit, vec![Input::DisplayChanged]);
            assert_eq!(command, Command::Close);
        });
    }

    #[test]
    fn picking_goes_on_when_a_game_leaves_full_screen() {
        win::on_hidden_desktop("ScreenshotixSameDisplayTest", || {
            let mut inputs = vec![Input::DisplayChanged];
            inputs.extend(selecting());
            let (_, command) = run_over(&capture::all_screens(), Purpose::Pick, inputs);
            assert_eq!(command, Command::Picked);
        });
    }

    #[test]
    fn held_escape_is_pressed_only_once() {
        let first = 1;
        let repeated = first | (KF_REPEAT as LPARAM) << 16;
        for state in [first, repeated, repeated] {
            unsafe { procedure(null_mut(), WM_KEYDOWN, VK_ESCAPE.into(), state) };
        }
        let inputs = INPUTS.with_borrow_mut(std::mem::take);
        assert_eq!(inputs, [Input::KeyDown(VK_ESCAPE)]);
    }

    #[test]
    fn picking_ends_after_the_button_is_released() {
        win::on_hidden_desktop("ScreenshotixPickTest", || {
            let (editor, command) = run_with(Purpose::Pick, selecting());
            assert_eq!(command, Command::Picked);
            let expected = Area::sized(100.0, 100.0, 500.0, 200.0);
            assert_eq!(editor.selection, Some(expected));
        });
    }

    #[test]
    fn picking_leaves_the_focus_where_it_was_and_ends_by_escape() {
        win::on_hidden_desktop("ScreenshotixFocusTest", || {
            let game = win::create_window("ScreenshotixGame", Some(DefWindowProcW), 0, &BOUNDS);
            let game = game.unwrap();
            unsafe {
                ShowWindow(game, SW_SHOW);
                SetActiveWindow(game);
            }
            let window = OverlayWindow::new(&BOUNDS, Purpose::Pick).unwrap();
            window.show(Purpose::Pick);
            assert_eq!(unsafe { GetActiveWindow() }, game);
            unsafe { procedure(window.0, WM_HOTKEY, 0, 0) };
            let escape = INPUTS.with_borrow_mut(VecDeque::pop_back);
            assert_eq!(escape, Some(Input::KeyDown(VK_ESCAPE)));
            drop(window);
            let window = OverlayWindow::new(&BOUNDS, Purpose::Edit).unwrap();
            window.show(Purpose::Edit);
            assert_eq!(unsafe { GetActiveWindow() }, window.0);
        });
    }

    #[test]
    fn window_is_painted_before_it_closes() {
        win::on_hidden_desktop("ScreenshotixPaintTest", || {
            let mut editor = editor(Purpose::Edit);
            let graphics = Graphics::new().unwrap();
            let window = OverlayWindow::new(&BOUNDS, Purpose::Edit).unwrap();
            let mut session = Session {
                window: window.0,
                graphics: &graphics,
                widths: TextWidths::new(&graphics).unwrap(),
                bounds: BOUNDS,
                first_half: None,
                is_changed: true,
            };
            window.show(Purpose::Edit);
            let mut surface = session.surface(&editor).unwrap();
            for input in selecting() {
                session.handle(&mut editor, input);
                session.paint(&mut editor, &mut surface).unwrap();
            }
        });
    }
}

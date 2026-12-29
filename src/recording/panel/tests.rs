use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use windows_sys::Win32::Foundation::{LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};
use windows_sys::Win32::System::Shutdown::ShutdownBlockReasonQuery;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, SetActiveWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, EnumThreadWindows, GWL_EXSTYLE, GetClassNameW, GetTopWindow,
    GetWindowDisplayAffinity, GetWindowLongW, GetWindowRect, IsWindowVisible, KillTimer, PM_REMOVE,
    PeekMessageW, SW_SHOWNA, SendMessageW, SetTimer, ShowWindow, WDA_EXCLUDEFROMCAPTURE,
    WINDOW_EX_STYLE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
};

use super::control::FOREGROUND_MESSAGE;
use super::panes::{FRAME_CLASS, PANE_CLASS, Pane};
use super::placing::Monitor;
use super::sheet::Font;
use super::*;
use crate::geometry::Point;
use crate::recording::timeline::SECOND;
use crate::texts::Texts;
use crate::win;

const STEP_MS: u32 = 30;
const LAST: Bounds = Bounds::sized(300, 200, 400, 300);

type Step = Box<dyn FnOnce()>;

thread_local! {
    static STEPS: RefCell<VecDeque<Step>> = const { RefCell::new(VecDeque::new()) };
    static ESCAPES: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
}

fn note_escape(_: HWND, is_wanted: bool) {
    ESCAPES.with_borrow_mut(|escapes| escapes.push(is_wanted));
}

pub fn ruler(text: &str, _: Font) -> f32 {
    text.chars().count() as f32 * 7.0
}

pub fn monitors() -> [Monitor; 2] {
    [("main", 0.0, 1.0), ("side", 2560.0, 1.5)].map(|(name, left, scale)| Monitor {
        name: name.to_owned(),
        area: Area::sized(left, 0.0, 2560.0, 1440.0),
        scale,
        maker: None,
    })
}

pub fn status(stage: Stage) -> Status {
    Status {
        stage,
        time: MediaTime(0),
        bytes: 0,
        room: u64::MAX,
        warning: None,
    }
}

fn board(subject: Subject) -> Board {
    let video = Video {
        last_region: Some(Region(LAST)),
        ..Video::default()
    };
    let screens = [("left", 0.0), ("right", 1000.0)].map(|(name, left)| Monitor {
        name: name.to_owned(),
        area: Area::sized(left, 0.0, 1000.0, 700.0),
        scale: 1.0,
        maker: None,
    });
    Board::new(subject, video, Vec::new(), screens.into(), Point::default())
}

#[derive(Clone, Debug, PartialEq)]
struct Shown {
    window: isize,
    class: String,
    bounds: Bounds,
    is_excluded: bool,
    style: u32,
}

unsafe extern "system" fn collect(window: HWND, shown: LPARAM) -> i32 {
    let mut name = [0; 64];
    let mut frame = RECT::default();
    let mut affinity = 0;
    unsafe {
        if IsWindowVisible(window) == 0 {
            return 1;
        }
        GetClassNameW(window, name.as_mut_ptr(), name.len() as i32);
        GetWindowRect(window, &raw mut frame);
        GetWindowDisplayAffinity(window, &raw mut affinity);
        (*(shown as *mut Vec<Shown>)).push(Shown {
            window: window as isize,
            class: win::from_wide(&name),
            bounds: win::bounds_of(&frame),
            is_excluded: affinity == WDA_EXCLUDEFROMCAPTURE,
            style: GetWindowLongW(window, GWL_EXSTYLE) as u32,
        });
    }
    1
}

fn shown() -> Vec<Shown> {
    let mut shown: Vec<Shown> = Vec::new();
    unsafe {
        let place = (&raw mut shown) as LPARAM;
        EnumThreadWindows(GetCurrentThreadId(), Some(collect), place)
    };
    shown.retain(|window| window.class.starts_with("ScreenshotixRecorder"));
    shown
}

fn reason_to_wait(window: isize) -> String {
    let mut text = [0; 64];
    let mut length = text.len() as u32;
    unsafe { ShutdownBlockReasonQuery(window as HWND, text.as_mut_ptr(), &raw mut length) };
    win::from_wide(&text)
}

fn open_program(style: WINDOW_EX_STYLE) -> HWND {
    let bounds = Bounds::sized(0, 0, 300, 200);
    let program = win::create_window("ScreenshotixBelow", Some(DefWindowProcW), style, &bounds);
    let program = program.unwrap();
    unsafe { ShowWindow(program, SW_SHOWNA) };
    program
}

fn count(shown: &[Shown], class: &str) -> usize {
    let same = shown.iter().filter(|window| window.class == class);
    same.count()
}

fn send_mouse(message: u32, place: (i32, i32)) {
    let holds = |window: &Shown| {
        let bounds = window.bounds;
        let place = Point::new(place.0 as f32, place.1 as f32);
        let area = bounds.relative_to(&Bounds::default());
        window.class == PANE_CLASS && area.contains(place)
    };
    if let Some(window) = shown().into_iter().find(holds) {
        let (x, y) = (place.0 - window.bounds.x, place.1 - window.bounds.y);
        let packed = (y << 16 | x & 0xFFFF) as LPARAM;
        unsafe { PostMessageW(window.window as HWND, message, 0, packed) };
    }
}

fn run(panel: Panel, steps: impl IntoIterator<Item = Step>) {
    STEPS.set(steps.into_iter().collect());
    let timer = unsafe { SetTimer(null_mut(), 0, STEP_MS, Some(act)) };
    panel.run().unwrap();
    unsafe { KillTimer(null_mut(), timer) };
}

unsafe extern "system" fn act(_: HWND, _: u32, _: usize, _: u32) {
    if let Some(step) = STEPS.with_borrow_mut(VecDeque::pop_front) {
        step();
    }
}

#[test]
fn windows_are_never_recorded_and_never_take_the_focus() {
    win::on_hidden_desktop("ScreenshotixPanelFocusTest", || {
        let program = open_program(0);
        unsafe { SetActiveWindow(program) };
        let graphics = Graphics::new().unwrap();
        let ruler = drawing::ruler(&graphics);
        let mut panes = Panes::new(&graphics).unwrap();
        let mut board = board(Subject::Region);
        let mut show = |board: &mut Board, plain: usize, frames: usize| {
            let scene = board.settled_scene(&ruler, Moment::now());
            panes.show(&scene, board.monitors()).unwrap();
            let shown = shown();
            assert_eq!(count(&shown, PANE_CLASS), plain);
            assert_eq!(count(&shown, FRAME_CLASS), frames);
            let offered = candidates();
            let is_offered = |handle| offered.iter().any(|window| window.handle == handle);
            assert!(is_offered(program as isize));
            for window in shown {
                assert!(window.is_excluded, "{window:?}");
                assert!(!is_offered(window.window), "{window:?}");
                let expected = WS_EX_NOACTIVATE | WS_EX_TOPMOST;
                assert_eq!(window.style & expected, expected, "{window:?}");
            }
            assert_eq!(unsafe { GetActiveWindow() }, program);
        };
        show(&mut board, 2, 0);
        board.take(status(Stage::Running(State::Recording)));
        show(&mut board, 1, 1);
        board.take(Status {
            warning: Some(Warning::NextFile),
            ..status(Stage::Running(State::Paused))
        });
        show(&mut board, 2, 1);
        board.take(status(Stage::Running(State::Finishing)));
        show(&mut board, 0, 0);
        board.take(status(Stage::Saving));
        show(&mut board, 1, 0);
    });
}

#[test]
fn session_is_asked_to_wait_as_long_as_the_film_is_seen() {
    win::on_hidden_desktop("ScreenshotixPanelSessionTest", || {
        let graphics = Graphics::new().unwrap();
        let ruler = drawing::ruler(&graphics);
        let mut panes = Panes::new(&graphics).unwrap();
        let mut board = board(Subject::Region);
        let mut reasons = |stage| -> Vec<String> {
            board.take(status(stage));
            let scene = board.settled_scene(&ruler, Moment::now());
            panes.show(&scene, board.monitors()).unwrap();
            let panes = shown().into_iter();
            let panes = panes.filter(|window| window.class == PANE_CLASS);
            panes.map(|pane| reason_to_wait(pane.window)).collect()
        };
        let reason = Texts::current().recording.in_progress;
        assert_eq!(reasons(Stage::Running(State::Recording)), [reason]);
        assert_eq!(reasons(Stage::Saving), [reason]);
    });
}

#[test]
fn window_is_excluded_before_its_first_show() {
    win::on_hidden_desktop("ScreenshotixPanelExclusionTest", || {
        let pane = Pane::new(0, &Bounds::sized(0, 0, 300, 200)).unwrap();
        assert_eq!(shown(), []);
        unsafe { ShowWindow(pane.window, SW_SHOWNA) };
        let [shown] = shown().try_into().unwrap();
        assert!(shown.is_excluded);
    });
}

#[test]
fn cursor_leaves_only_with_the_pane_below_it() {
    win::on_hidden_desktop("ScreenshotixPanelLeaveTest", || {
        let [hint, film] = [LAST; 2].map(|bounds| Pane::new(0, &bounds).unwrap());
        for window in [hint.window, film.window] {
            unsafe { SendMessageW(window, WM_MOUSEMOVE, 0, 0) };
            assert!(matches!(next_input(), Some(Input::Move(_))));
        }
        drop(hint);
        assert_eq!(next_input(), None);
        drop(film);
        assert_eq!(next_input(), Some(Input::Leave));
    });
}

#[test]
fn change_of_the_screens_is_noticed_without_another_message() {
    win::on_hidden_desktop("ScreenshotixPanelScreensTest", || {
        let control = Control::new(note_escape).unwrap();
        let pane = Pane::new(0, &LAST).unwrap();
        for (window, change) in [
            (control.window, WM_DISPLAYCHANGE),
            (pane.window, WM_DPICHANGED),
        ] {
            let mut message = MSG::default();
            unsafe {
                SendMessageW(window, change, 0, 0);
                assert_ne!(
                    PeekMessageW(&raw mut message, control.window, 0, 0, PM_REMOVE),
                    0
                );
                DispatchMessageW(&raw const message);
            }
            assert_eq!(next_input(), Some(Input::MonitorsChanged));
        }
    });
}

#[test]
fn frame_leaves_the_recorded_place_free() {
    win::on_hidden_desktop("ScreenshotixPanelFrameTest", || {
        let graphics = Graphics::new().unwrap();
        let ruler = drawing::ruler(&graphics);
        let mut panes = Panes::new(&graphics).unwrap();
        let mut board = board(Subject::Region);
        board.take(status(Stage::Running(State::Recording)));
        let scene = board.settled_scene(&ruler, Moment::now());
        panes.show(&scene, board.monitors()).unwrap();
        let frame = shown()
            .into_iter()
            .find(|window| window.class == FRAME_CLASS);
        let frame = frame.unwrap();
        assert_eq!(frame.bounds, Bounds::sized(295, 195, 410, 310));
        let is_red = |x: i32, y: i32| unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            GetWindowRgn(frame.window as HWND, region);
            let is_inside = PtInRegion(region, x, y) != 0;
            DeleteObject(region);
            is_inside
        };
        for (x, y) in [(0, 0), (31, 4), (4, 31), (409, 0), (0, 309), (409, 309)] {
            assert!(is_red(x, y), "{x} {y}");
        }
        for (x, y) in [(5, 5), (32, 4), (205, 2), (205, 155), (404, 304)] {
            assert!(!is_red(x, y), "{x} {y}");
        }
    });
}

#[test]
fn panel_goes_from_the_choice_to_the_end_by_messages() {
    win::on_hidden_desktop("ScreenshotixPanelRunTest", || {
        let orders: Rc<RefCell<Vec<Order>>> = Rc::default();
        let kept = Rc::clone(&orders);
        let report = move |order, _| kept.borrow_mut().push(order);
        let board = board(Subject::Region);
        let (panel, remote) = Panel::with_board(board, note_escape, report).unwrap();
        let control = panel.control.window as isize;
        let press = |message, place| -> Step { Box::new(move || send_mouse(message, place)) };
        let tell = |stage| -> Step {
            let remote = remote.clone();
            Box::new(move || remote.show(status(stage)))
        };
        let zero = Moment(Moment::now().0 + 60 * SECOND);
        let seen: Rc<RefCell<Vec<Vec<Shown>>>> = Rc::default();
        let look = || -> Step {
            let seen = Rc::clone(&seen);
            Box::new(move || seen.borrow_mut().push(shown()))
        };
        run(
            panel,
            [
                press(WM_LBUTTONDOWN, (1100, 50)),
                press(WM_MOUSEMOVE, (1500, 350)),
                press(WM_LBUTTONUP, (1500, 350)),
                tell(Stage::Running(State::Counting { zero })),
                press(WM_LBUTTONDOWN, (1300, 200)),
                press(WM_LBUTTONUP, (1300, 200)),
                look(),
                tell(Stage::Running(State::Recording)),
                look(),
                tell(Stage::Choosing),
                Box::new(move || unsafe {
                    PostMessageW(control as HWND, WM_HOTKEY, 0, 0);
                }),
            ],
        );
        assert_eq!(orders.take(), [Order::SkipCountdown, Order::Close]);
        let [counting, recording] = seen.take().try_into().unwrap();
        assert_eq!(count(&counting, PANE_CLASS), 2);
        let is_frame = |window: &&Shown| window.class == FRAME_CLASS;
        let frame = recording.iter().find(is_frame).unwrap();
        assert_eq!(frame.bounds, Bounds::sized(1095, 45, 410, 310));
        assert_eq!(shown(), []);
        assert_eq!(ESCAPES.take(), [true, false, true, false]);
        remote.show(status(Stage::Choosing));
    });
}

#[test]
fn another_thread_starts_and_closes_the_panel() {
    win::on_hidden_desktop("ScreenshotixPanelCloseTest", || {
        let orders: Rc<RefCell<Vec<Order>>> = Rc::default();
        let kept = Rc::clone(&orders);
        let report = move |order, _| kept.borrow_mut().push(order);
        let board = board(Subject::Screen);
        let (panel, remote) = Panel::with_board(board, note_escape, report).unwrap();
        let closing = std::thread::spawn(move || {
            remote.start();
            remote.show(status(Stage::Running(State::Recording)));
            remote.close();
        });
        panel.run().unwrap();
        closing.join().unwrap();
        let [order] = orders.take().try_into().unwrap();
        let expected = Target::Screen("left".to_owned());
        assert!(matches!(order, Order::Start { target, .. } if target == expected));
    });
}

#[test]
fn panel_comes_back_over_a_program_that_covers_it() {
    win::on_hidden_desktop("ScreenshotixPanelRaiseTest", || {
        let report = |order, _| panic!("{order:?}");
        let board = board(Subject::Screen);
        let (panel, remote) = Panel::with_board(board, note_escape, report).unwrap();
        let control = panel.control.window as isize;
        let is_on_top = |window: HWND| unsafe { GetTopWindow(null_mut()) } == window;
        let seen: Rc<RefCell<Vec<bool>>> = Rc::default();
        let (covered, raised) = (Rc::clone(&seen), Rc::clone(&seen));
        remote.show(status(Stage::Running(State::Recording)));
        run(
            panel,
            [
                Box::new(move || {
                    let program = open_program(WS_EX_TOPMOST);
                    unsafe { PostMessageW(control as HWND, FOREGROUND_MESSAGE, 0, 0) };
                    covered.borrow_mut().push(is_on_top(program));
                }) as Step,
                Box::new(move || {
                    let mut own = shown().into_iter();
                    let is_raised = own.any(|window| is_on_top(window.window as HWND));
                    raised.borrow_mut().push(is_raised);
                    remote.close();
                }),
            ],
        );
        assert_eq!(seen.take(), [true, true]);
    });
}

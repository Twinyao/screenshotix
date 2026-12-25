use std::path::PathBuf;
use std::process::Child;
use std::ptr::null_mut;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use std::{env, io, mem};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, DefWindowProcW, DestroyWindow, DispatchMessageW, EndMenu,
    GetMessageW, KillTimer, MSG, MSGFLT_ALLOW, PostMessageW, RegisterWindowMessageW, SetTimer,
    WM_APP, WM_CLOSE, WM_ENDSESSION, WM_HOTKEY, WM_TIMER,
};

use crate::NAME;
use crate::events::{self, Event, Source};
use crate::hotkey::Hotkey;
use crate::launch::{Launch, windows_folder};
use crate::pages::{self, Page};
use crate::session::{self, Outcome, Report};
use crate::settings::{Mode, Settings};
use crate::texts::Texts;
use crate::tray::{self, Item, Tray};
use crate::update;
use crate::win::{self, wide};

const WINDOW_CLASS: &str = "ScreenshotixAgent";
const TRAY_MESSAGE: u32 = WM_APP + 1;
const FINISHED_MESSAGE: u32 = WM_APP + 2;
const RELOAD_REQUEST: u32 = WM_APP + 3;
const PAUSE_REQUEST: u32 = WM_APP + 4;
const SHOT_REQUEST: u32 = WM_APP + 5;
const OPEN_REQUEST: u32 = WM_APP + 6;
const PROBE_HOTKEY_ID: i32 = 100;
const PAUSE_TIMER: usize = 1;
const TRAY_TIMER: usize = 2;
const PAUSE_LIMIT_MS: u32 = 15_000;
const TRAY_RETRY_MS: u32 = 2_000;
const MENU_FADE: Duration = Duration::from_millis(500);
const WINDOW_FADE: Duration = Duration::from_millis(350);

#[derive(Clone, Copy)]
pub enum Request {
    Reload,
    PauseHotkeys,
    Shoot(Mode),
    OpenWindow,
    Quit,
}

pub fn send(request: Request) -> bool {
    let (message, detail) = match request {
        Request::Reload => (RELOAD_REQUEST, 0),
        Request::PauseHotkeys => (PAUSE_REQUEST, 0),
        Request::Shoot(mode) => (SHOT_REQUEST, mode as usize),
        Request::OpenWindow => (OPEN_REQUEST, 0),
        Request::Quit => (WM_CLOSE, 0),
    };
    win::post(WINDOW_CLASS, message, detail)
}

pub fn is_running() -> bool {
    win::find_window(WINDOW_CLASS).is_some()
}

pub fn is_free(hotkey: Hotkey) -> bool {
    let is_registered = register(null_mut(), PROBE_HOTKEY_ID, hotkey);
    if is_registered {
        unsafe { UnregisterHotKey(null_mut(), PROBE_HOTKEY_ID) };
    }
    is_registered
}

pub fn run(first_page: Option<Page>) -> io::Result<()> {
    let _ = env::set_current_dir(windows_folder());
    let mut agent = Agent::new()?;
    let _ = update::remove_previous();
    agent.show_tray();
    agent.register_hotkeys();
    if let Some(page) = first_page {
        agent.open_page(page);
    }
    let mut message = MSG::default();
    while agent.is_active && unsafe { GetMessageW(&raw mut message, null_mut(), 0, 0) } > 0 {
        unsafe { DispatchMessageW(&raw const message) };
        while agent.is_active
            && let Some(event) = events::pop()
        {
            agent.handle(event);
        }
    }
    let work = agent.work.take();
    drop(agent);
    if let Some(work) = work {
        let _ = work.join();
    }
    session::wait_for_saving();
    Ok(())
}

struct Agent {
    window: HWND,
    tray: Tray,
    settings: Settings,
    page_window: Option<Child>,
    notified_file: Option<PathBuf>,
    taken_hotkeys: Vec<Hotkey>,
    work: Option<JoinHandle<()>>,
    sender: Sender<Outcome>,
    outcomes: Receiver<Outcome>,
    is_active: bool,
}

impl Agent {
    fn new() -> io::Result<Self> {
        let window = win::create_hidden_window(WINDOW_CLASS, Some(procedure))?;
        for message in [taskbar_created(), TRAY_MESSAGE] {
            unsafe { ChangeWindowMessageFilterEx(window, message, MSGFLT_ALLOW, null_mut()) };
        }
        let (sender, outcomes) = channel();
        Ok(Self {
            window,
            tray: Tray::new(window, TRAY_MESSAGE),
            settings: Settings::load(&Settings::file()),
            page_window: None,
            notified_file: None,
            taken_hotkeys: Vec::new(),
            work: None,
            sender,
            outcomes,
            is_active: true,
        })
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::ShotRequested(mode, source) => self.shoot(mode, source),
            Event::ShotFinished => {
                while let Ok(outcome) = self.outcomes.try_recv() {
                    self.report(outcome);
                }
            }
            Event::MenuRequested(point) => self.show_menu(point),
            Event::PageRequested(page) => self.open_page(page),
            Event::QuietSwitched => self.switch_quiet(),
            Event::NotificationClicked => self.edit_notified_file(),
            Event::TaskbarCreated => self.show_tray(),
            Event::SettingsChanged | Event::TimerElapsed(PAUSE_TIMER) => self.reload(),
            Event::HotkeysPaused => {
                self.unregister_hotkeys();
                unsafe { SetTimer(self.window, PAUSE_TIMER, PAUSE_LIMIT_MS, None) };
            }
            Event::TimerElapsed(_) => self.show_tray(),
            Event::QuitRequested => self.is_active = false,
        }
    }

    fn edit_notified_file(&mut self) {
        if let Some(file) = self.notified_file.clone() {
            self.start(move || session::edit(&file));
        }
    }

    fn shoot(&mut self, mode: Mode, source: Source) {
        let pause = match source {
            Source::Hotkey => Duration::ZERO,
            Source::Menu => MENU_FADE,
            Source::Window => WINDOW_FADE,
        };
        let work = move || session::take(mode, pause);
        let is_instant = !matches!(mode, Mode::Region | Mode::Scrolling);
        if self.settings.is_quiet && is_instant && !self.is_busy() {
            self.spawn(work);
        } else {
            self.start(work);
        }
    }

    fn start(&mut self, work: impl FnOnce() -> Outcome + Send + 'static) {
        if !self.is_busy() {
            self.work = Some(self.spawn(work));
        }
    }

    fn is_busy(&self) -> bool {
        self.work.as_ref().is_some_and(|work| !work.is_finished())
    }

    fn spawn(&self, work: impl FnOnce() -> Outcome + Send + 'static) -> JoinHandle<()> {
        let window = self.window as usize;
        let sender = self.sender.clone();
        thread::spawn(move || {
            let _ = sender.send(work());
            unsafe { PostMessageW(window as HWND, FINISHED_MESSAGE, 0, 0) };
        })
    }

    fn report(&mut self, outcome: Outcome) {
        let texts = Texts::current();
        let is_quiet = self.settings.is_quiet;
        match outcome {
            Err(error) => self.complain(&error),
            Ok(Report::Copied) if !is_quiet => self.notify(texts.copied, NAME, None),
            Ok(Report::Saved(file)) if !is_quiet => {
                let name = file.file_name().unwrap_or_default();
                let name = name.to_string_lossy().into_owned();
                self.notify(texts.saved, &name, Some(file));
            }
            Ok(_) => {}
        }
    }

    fn notify(&mut self, title: &str, text: &str, file: Option<PathBuf>) {
        self.notified_file = file;
        self.tray.notify(title, text);
    }

    fn complain(&mut self, error: &io::Error) {
        self.notify(Texts::current().failed, &error.to_string(), None);
    }

    fn show_menu(&self, point: POINT) {
        let texts = Texts::current();
        let shot = |title: &str, mode| {
            let hotkey = self.settings.hotkeys.get(mode);
            let title = hotkey.map_or(title.to_owned(), |hotkey| format!("{title}\t{hotkey}"));
            Item::Action(title, Event::ShotRequested(mode, Source::Menu))
        };
        let page = |title: &str, page| Item::Action(title.to_owned(), Event::PageRequested(page));
        let items = [
            shot(texts.take_shot, Mode::Region),
            shot(texts.scrolling_shot, Mode::Scrolling),
            Item::Separator,
            page(texts.history, Page::History),
            Item::Switch(
                texts.quiet_mode.to_owned(),
                self.settings.is_quiet,
                Event::QuietSwitched,
            ),
            page(texts.settings, Page::Settings),
            page(texts.about, Page::About),
            page(texts.check_for_updates, Page::Updates),
            Item::Separator,
            Item::Action(texts.exit.to_owned(), Event::QuitRequested),
        ];
        if let Some(event) = self.tray.choose(point, &items) {
            events::forget_menu_requests();
            events::push(event);
        }
    }

    fn switch_quiet(&mut self) {
        let switch = |settings: &mut Settings| settings.is_quiet = !settings.is_quiet;
        match Settings::update(&Settings::file(), switch) {
            Ok(settings) => {
                self.settings = settings;
                pages::send(pages::Request::Reload);
            }
            Err(error) => self.complain(&error),
        }
    }

    fn show_tray(&mut self) {
        if !self.tray.show() {
            unsafe { SetTimer(self.window, TRAY_TIMER, TRAY_RETRY_MS, None) };
            return;
        }
        let was_late = unsafe { KillTimer(self.window, TRAY_TIMER) } != 0;
        if was_late {
            self.taken_hotkeys.clear();
            self.reload();
        }
    }

    fn open_page(&mut self, page: Page) {
        let is_starting = self
            .page_window
            .as_mut()
            .is_some_and(|process| process.try_wait().is_ok_and(|status| status.is_none()));
        if pages::send(pages::Request::Open(page)) || is_starting {
            return;
        }
        match Launch::Window(page).start() {
            Ok(process) => self.page_window = Some(process),
            Err(error) => self.complain(&error),
        }
    }

    fn reload(&mut self) {
        self.settings = Settings::load(&Settings::file());
        Texts::switch_to(self.settings.language);
        self.unregister_hotkeys();
        self.register_hotkeys();
    }

    fn register_hotkeys(&mut self) {
        let taken: Vec<Hotkey> = (0..)
            .zip(Mode::ALL.map(|mode| self.settings.hotkeys.get(mode)))
            .filter_map(|(id, hotkey)| hotkey.filter(|hotkey| !register(self.window, id, *hotkey)))
            .collect();
        let known = mem::replace(&mut self.taken_hotkeys, taken);
        if self.taken_hotkeys == known || self.taken_hotkeys.is_empty() {
            return;
        }
        let texts = Texts::current();
        let lines: Vec<String> = self
            .taken_hotkeys
            .iter()
            .map(|hotkey| format!("{hotkey}: {}", texts.refusal(*hotkey)))
            .collect();
        self.notify(NAME, &lines.join("\n"), None);
    }

    fn unregister_hotkeys(&self) {
        unsafe { KillTimer(self.window, PAUSE_TIMER) };
        for id in 0..Mode::ALL.len() as i32 {
            unsafe { UnregisterHotKey(self.window, id) };
        }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let is_closing = pages::send(pages::Request::Close);
        if let Some(process) = self.page_window.as_mut().filter(|_| !is_closing) {
            let _ = process.kill();
        }
        self.unregister_hotkeys();
        self.tray.hide();
        unsafe { DestroyWindow(self.window) };
    }
}

fn register(window: HWND, id: i32, hotkey: Hotkey) -> bool {
    let modifiers = hotkey.modifiers | MOD_NOREPEAT;
    unsafe { RegisterHotKey(window, id, modifiers, u32::from(hotkey.key)) != 0 }
}

fn shot_event(mode: usize, source: Source) -> Option<Event> {
    let mode = Mode::ALL.get(mode)?;
    Some(Event::ShotRequested(*mode, source))
}

fn taskbar_created() -> u32 {
    unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    let event = match message {
        WM_HOTKEY => shot_event(first, Source::Hotkey),
        SHOT_REQUEST => shot_event(first, Source::Window),
        FINISHED_MESSAGE => Some(Event::ShotFinished),
        RELOAD_REQUEST => Some(Event::SettingsChanged),
        PAUSE_REQUEST => Some(Event::HotkeysPaused),
        OPEN_REQUEST => Some(Event::PageRequested(Page::Capture)),
        WM_TIMER => Some(Event::TimerElapsed(first)),
        WM_CLOSE => Some(Event::QuitRequested),
        WM_ENDSESSION if first != 0 => {
            session::wait_for_saving();
            None
        }
        TRAY_MESSAGE => tray::event(first, second),
        _ if message == taskbar_created() => Some(Event::TaskbarCreated),
        _ => None,
    };
    let Some(event) = event else {
        return unsafe { DefWindowProcW(window, message, first, second) };
    };
    if message != WM_TIMER && message != FINISHED_MESSAGE {
        unsafe { EndMenu() };
    }
    events::push(event);
    0
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

    use super::*;
    use crate::win::on_hidden_desktop;

    #[test]
    fn closing_the_hidden_window_stops_the_agent() {
        on_hidden_desktop("ScreenshotixQuitTest", || {
            let agent = Agent::new().unwrap();
            unsafe { SendMessageW(agent.window, WM_CLOSE, 0, 0) };
            assert!(matches!(events::pop(), Some(Event::QuitRequested)));
        });
    }

    #[test]
    fn window_asks_for_the_chosen_shot() {
        on_hidden_desktop("ScreenshotixShotTest", || {
            let agent = Agent::new().unwrap();
            for mode in Mode::ALL {
                unsafe { SendMessageW(agent.window, SHOT_REQUEST, mode as usize, 0) };
                assert!(matches!(
                    events::pop(),
                    Some(Event::ShotRequested(chosen, Source::Window)) if chosen == mode
                ));
            }
            unsafe { SendMessageW(agent.window, SHOT_REQUEST, 99, 0) };
            assert!(events::pop().is_none());
        });
    }

    #[test]
    fn notification_remembers_only_its_own_file() {
        on_hidden_desktop("ScreenshotixNotifyTest", || {
            let mut agent = Agent::new().unwrap();
            agent.settings.is_quiet = false;
            let file = PathBuf::from("shot.png");
            let cases = [
                (Ok(Report::Saved(file.clone())), Some(file.clone())),
                (Ok(Report::Cancelled), Some(file.clone())),
                (Ok(Report::Copied), None),
                (Ok(Report::Saved(file.clone())), Some(file)),
                (Err(io::ErrorKind::NotFound.into()), None),
            ];
            for (outcome, expected) in cases {
                agent.report(outcome);
                assert_eq!(agent.notified_file, expected);
            }
        });
    }

    #[test]
    fn busy_agent_refuses_a_second_start_but_not_a_spawn() {
        on_hidden_desktop("ScreenshotixBusyTest", || {
            let mut agent = Agent::new().unwrap();
            let (finish, is_finished) = channel::<()>();
            let long_work = move || {
                let _ = is_finished.recv();
                Ok(Report::Cancelled)
            };
            agent.start(long_work);
            agent.start(|| Ok(Report::Copied));
            agent.spawn(|| Ok(Report::Copied)).join().unwrap();
            assert_eq!(agent.outcomes.recv().unwrap().unwrap(), Report::Copied);
            drop(finish);
            agent.work.take().unwrap().join().unwrap();
            assert_eq!(agent.outcomes.recv().unwrap().unwrap(), Report::Cancelled);
            assert!(agent.outcomes.try_recv().is_err());
            agent.start(|| Ok(Report::Copied));
            assert_eq!(agent.outcomes.recv().unwrap().unwrap(), Report::Copied);
        });
    }

    #[test]
    fn taken_hotkey_is_reported_once() {
        on_hidden_desktop("ScreenshotixTakenTest", || {
            let mut agent = Agent::new().unwrap();
            let rival = win::create_hidden_window("ScreenshotixRival", Some(DefWindowProcW));
            let hotkey: Hotkey = "Ctrl+Alt+Shift+Win+F24".parse().unwrap();
            assert!(register(rival.unwrap(), 0, hotkey));
            for mode in Mode::ALL {
                agent.settings.hotkeys.set(mode, Some(hotkey));
            }
            for is_first in [true, false] {
                agent.notified_file = Some(PathBuf::from("shot.png"));
                agent.register_hotkeys();
                assert_eq!(agent.notified_file.is_none(), is_first);
                assert_eq!(agent.taken_hotkeys.len(), Mode::ALL.len());
            }
        });
    }
}

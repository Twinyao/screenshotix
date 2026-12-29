mod menu;
mod recorder;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::process::Child;
use std::ptr::null_mut;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use std::{env, io, mem};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, DefWindowProcW, DestroyWindow, DispatchMessageW, EndMenu,
    GetMessageW, KillTimer, MSG, MSGFLT_ALLOW, PostMessageW, RegisterWindowMessageW, SetTimer,
    WM_APP, WM_CLOSE, WM_COPYDATA, WM_ENDSESSION, WM_HOTKEY, WM_TIMER,
};

use self::recorder::{Parting, Recorder, State};
use crate::events::{self, Event, Source};
use crate::hotkey::Hotkey;
use crate::launch::{Launch, windows_folder};
use crate::pages::{self, Page};
use crate::recording::messages::{News, Order};
use crate::recording::timeline::{Moment, SECOND};
use crate::recording::{Subject, draft};
use crate::session::{self, Outcome, Report};
use crate::settings::{Action, Mode, Settings};
use crate::texts::Texts;
use crate::tray::{self, Tray};
use crate::update;
use crate::win::{self, wide};
use crate::{NAME, library};

pub(crate) const WINDOW_CLASS: &str = "ScreenshotixAgent";
const TRAY_MESSAGE: u32 = WM_APP + 1;
const FINISHED_MESSAGE: u32 = WM_APP + 2;
const RELOAD_REQUEST: u32 = WM_APP + 3;
const PAUSE_REQUEST: u32 = WM_APP + 4;
const SHOT_REQUEST: u32 = WM_APP + 5;
const OPEN_REQUEST: u32 = WM_APP + 6;
const RECORD_REQUEST: u32 = WM_APP + 7;
const RECORDER_GONE_MESSAGE: u32 = WM_APP + 8;
const KEEPS_MENU: [u32; 2] = [WM_TIMER, FINISHED_MESSAGE];
const PROBE_HOTKEY_ID: i32 = 100;
const PAUSE_TIMER: usize = 1;
const TRAY_TIMER: usize = 2;
const PAUSE_LIMIT_MS: u32 = 15_000;
const TRAY_RETRY_MS: u32 = 2_000;
const MENU_FADE: Duration = Duration::from_millis(500);
const WINDOW_FADE: Duration = Duration::from_millis(350);
const NEXT_RECORDING_LIMIT: i64 = 10 * SECOND;

#[derive(Clone, Copy)]
pub enum Request {
    Reload,
    PauseHotkeys,
    Shoot(Mode),
    Record(Subject),
    OpenWindow,
    Quit,
}

pub fn send(request: Request) -> bool {
    let (message, detail) = match request {
        Request::Reload => (RELOAD_REQUEST, 0),
        Request::PauseHotkeys => (PAUSE_REQUEST, 0),
        Request::Shoot(mode) => (SHOT_REQUEST, mode as usize),
        Request::Record(subject) => (RECORD_REQUEST, subject as usize),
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
    if let Ok(drafts) = draft::folder() {
        draft::remove_empty(&drafts);
    }
    agent.show_tray();
    agent.register_hotkeys();
    agent.recorder.adopt();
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
    let nobody = Recorder::new(null_mut(), 0);
    let mut recorder = mem::replace(&mut agent.recorder, nobody);
    drop(agent);
    let parting = recorder.finish();
    if let Some(work) = work {
        let _ = work.join();
    }
    session::wait_for_saving();
    result_of(parting)
}

fn result_of(parting: Parting) -> io::Result<()> {
    let texts = &Texts::current().video;
    let detail = match parting {
        Parting::Usual | Parting::Told => return Ok(()),
        Parting::Failed(error) => return Err(error),
        Parting::Interrupted(Some(draft)) => draft.display().to_string(),
        Parting::Interrupted(None) => texts.nothing_recorded.to_owned(),
    };
    let text = format!("{}\n{detail}", texts.interrupted);
    Err(io::Error::other(text))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Notified {
    Shot(PathBuf),
    Video(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NextRecording {
    subject: Subject,
    source: Source,
    asked: Moment,
}

impl NextRecording {
    fn is_awaited(&self) -> bool {
        Moment::now().0 - self.asked.0 <= NEXT_RECORDING_LIMIT
    }
}

struct Agent {
    window: HWND,
    tray: Tray,
    settings: Settings,
    page_window: Option<Child>,
    notified: Option<Notified>,
    taken_hotkeys: Vec<Hotkey>,
    work: Option<JoinHandle<()>>,
    recorder: Recorder,
    next_recording: Option<NextRecording>,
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
            notified: None,
            taken_hotkeys: Vec::new(),
            work: None,
            recorder: Recorder::new(window, RECORDER_GONE_MESSAGE),
            next_recording: None,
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
            Event::RecordingRequested(subject, source) => self.record(subject, source),
            Event::PauseRequested(source) => {
                Order::Pause(source.moment()).send();
            }
            Event::StopRequested => {
                Order::Finish(Moment::now()).send();
            }
            Event::NewsHeard(news) => self.hear(news),
            Event::RecorderGone => self.part_with_recorder(),
            Event::NotificationClicked => self.open_notified_file(),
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

    fn open_notified_file(&mut self) {
        match self.notified.clone() {
            Some(Notified::Shot(file)) => self.start(move || session::edit(&file)),
            Some(Notified::Video(file)) => {
                self.spawn(move || library::show_in_folder(&file).map(|()| Report::Cancelled));
            }
            None => {}
        }
    }

    fn record(&mut self, subject: Subject, source: Source) {
        if !self.recorder.is_running() {
            self.start_recorder(subject, source);
        } else if self.recorder.is_ending() {
            self.next_recording = Some(NextRecording {
                subject,
                source,
                asked: source.moment(),
            });
        } else if let Source::Hotkey(pressed) = source {
            Order::Toggle(pressed).send();
        }
    }

    fn start_recorder(&mut self, subject: Subject, source: Source) {
        let is_minimizing = source == Source::Window && pages::send(pages::Request::Minimize);
        let pause = if is_minimizing {
            WINDOW_FADE
        } else {
            Duration::ZERO
        };
        self.recorder.start(subject, pause);
    }

    fn hear(&mut self, news: News) {
        self.recorder.state = State::after(&news);
        self.tray.mark(self.recorder.is_recording());
        if self.settings.is_quiet && !news.is_fault() {
            return;
        }
        let Some((title, text)) = news.words() else {
            return;
        };
        let (text, file) = match (news.kept(), &news) {
            (Some(draft), _) => {
                let is_kept = Texts::current().video.rest_is_kept;
                (format!("{text}\n{is_kept}"), Some(draft.to_owned()))
            }
            (None, News::Saved { files, .. }) => (text, files.first().cloned()),
            _ => (text, None),
        };
        self.notify(title, &text, file.map(Notified::Video));
    }

    fn part_with_recorder(&mut self) {
        while let Some(parting) = self.recorder.part() {
            self.tray.mark(false);
            if !matches!(parting, Parting::Usual) {
                self.next_recording = None;
            }
            self.tell_about_parting(parting);
        }
        let next = self.next_recording.take();
        if let Some(next) = next.filter(NextRecording::is_awaited) {
            self.record(next.subject, next.source);
        }
    }

    fn tell_about_parting(&mut self, parting: Parting) {
        let texts = &Texts::current().video;
        match parting {
            Parting::Usual | Parting::Told => {}
            Parting::Failed(error) => self.complain(&error),
            Parting::Interrupted(Some(draft)) => {
                let draft = Some(Notified::Video(draft));
                self.notify(texts.interrupted, texts.rest_is_kept, draft);
            }
            Parting::Interrupted(None) => {
                self.notify(texts.interrupted, texts.nothing_recorded, None);
            }
        }
    }

    fn shoot(&mut self, mode: Mode, source: Source) {
        let pause = match source {
            Source::Hotkey(_) => Duration::ZERO,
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
                self.notify(
                    texts.saved,
                    &library::name_of(&file),
                    Some(Notified::Shot(file)),
                );
            }
            Ok(_) => {}
        }
    }

    fn notify(&mut self, title: &str, text: &str, file: Option<Notified>) {
        self.notified = file;
        self.tray.notify(title, text);
    }

    fn complain(&mut self, error: &io::Error) {
        self.notify(Texts::current().failed, &error.to_string(), None);
    }

    fn show_menu(&mut self, point: POINT) {
        let items = self.menu_items();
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
            .zip(Action::ALL.map(|action| self.settings.hotkeys.get(action)))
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
        for id in 0..Action::ALL.len() as i32 {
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

fn hotkey_event(id: usize, pressed: Moment) -> Option<Event> {
    let source = Source::Hotkey(pressed);
    Some(match *Action::ALL.get(id)? {
        Action::Shoot(mode) => Event::ShotRequested(mode, source),
        Action::Record => Event::RecordingRequested(Subject::Region, source),
        Action::RecordSame => Event::RecordingRequested(Subject::Same, source),
        Action::Pause => Event::PauseRequested(source),
    })
}

fn shot_event(mode: usize) -> Option<Event> {
    let mode = Mode::ALL.get(mode)?;
    Some(Event::ShotRequested(*mode, Source::Window))
}

fn recording_event(subject: usize) -> Option<Event> {
    let subject = Subject::ALL.get(subject)?;
    Some(Event::RecordingRequested(*subject, Source::Window))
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
        WM_HOTKEY => hotkey_event(first, Moment::of_message()),
        SHOT_REQUEST => shot_event(first),
        RECORD_REQUEST => recording_event(first),
        WM_COPYDATA => {
            let data = unsafe { (second as *const COPYDATASTRUCT).as_ref() };
            let news = data.and_then(|data| unsafe { News::of(data) });
            news.map(Event::NewsHeard)
        }
        RECORDER_GONE_MESSAGE => Some(Event::RecorderGone),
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
    if !KEEPS_MENU.contains(&message) {
        unsafe { EndMenu() };
    }
    events::push(event);
    0
}

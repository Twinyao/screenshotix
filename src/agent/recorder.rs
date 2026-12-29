use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, SystemTime};
use std::{fs, io, mem};

use windows_sys::Win32::Foundation::{FILETIME, HWND, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW};

use crate::launch::Launch;
use crate::recording::messages::{News, Order, RECORDER_CLASS, TOLD_FAILURE};
use crate::recording::timeline::Moment;
use crate::recording::{Subject, draft};
use crate::{library, win};

const FINISHING_POLL: Duration = Duration::from_millis(100);
const TOLD_CODE: i32 = TOLD_FAILURE as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Waiting,
    Recording,
    Paused,
    Saving,
    Over,
    Faulty,
}

impl State {
    pub const fn after(news: &News) -> Self {
        match news {
            News::Waiting => Self::Waiting,
            News::Recording => Self::Recording,
            News::Paused => Self::Paused,
            News::Saving => Self::Saving,
            _ if news.is_fault() => Self::Faulty,
            News::Saved { .. } | News::Deleted | News::Cancelled | News::Failed { .. } => {
                Self::Over
            }
        }
    }
}

#[derive(Debug)]
pub enum Parting {
    Usual,
    Told,
    Failed(io::Error),
    Interrupted(Option<PathBuf>),
}

pub struct Recorder {
    window: HWND,
    message: u32,
    pub state: State,
    started: Option<SystemTime>,
    sender: Sender<io::Result<i32>>,
    exits: Receiver<io::Result<i32>>,
}

impl Recorder {
    pub fn new(window: HWND, message: u32) -> Self {
        let (sender, exits) = channel();
        Self {
            window,
            message,
            state: State::Waiting,
            started: None,
            sender,
            exits,
        }
    }

    pub fn is_running(&mut self) -> bool {
        self.started.is_some() || self.adopt()
    }

    pub const fn is_recording(&self) -> bool {
        matches!(self.state, State::Recording | State::Paused)
    }

    pub const fn is_ending(&self) -> bool {
        matches!(self.state, State::Saving | State::Over | State::Faulty)
    }

    pub fn start(&mut self, subject: Subject, pause: Duration) {
        self.watch(SystemTime::now(), move || {
            thread::sleep(pause);
            let status = Launch::Record(subject).start()?.wait()?;
            Ok(status.code().unwrap_or_default())
        });
    }

    pub fn adopt(&mut self) -> bool {
        let Some(window) = win::find_window(RECORDER_CLASS) else {
            self.state = State::Waiting;
            return false;
        };
        if let Ok(process) = process_of(window) {
            let started = start_of(&process).unwrap_or_else(|_| SystemTime::now());
            self.watch(started, move || exit_code(&process));
        }
        Order::Report.send();
        true
    }

    pub fn watch(
        &mut self,
        started: SystemTime,
        wait: impl FnOnce() -> io::Result<i32> + Send + 'static,
    ) {
        self.state = State::Waiting;
        self.started = Some(started);
        let (window, message) = (self.window as usize, self.message);
        let sender = self.sender.clone();
        thread::spawn(move || {
            let _ = sender.send(wait());
            unsafe { PostMessageW(window as HWND, message, 0, 0) };
        });
    }

    pub fn part(&mut self) -> Option<Parting> {
        let exit = self.exits.try_recv().ok()?;
        Some(self.explain(exit))
    }

    pub fn finish(&mut self) -> Parting {
        let order = Order::Finish(Moment::now());
        let mut is_told = false;
        while self.is_running() {
            is_told = is_told || order.send();
            if let Ok(exit) = self.exits.recv_timeout(FINISHING_POLL) {
                return self.explain(exit);
            }
        }
        Parting::Usual
    }

    fn explain(&mut self, exit: io::Result<i32>) -> Parting {
        let started = self.started.take().unwrap_or(SystemTime::UNIX_EPOCH);
        let state = mem::replace(&mut self.state, State::Waiting);
        match (exit, state) {
            (Err(error), _) => Parting::Failed(error),
            (Ok(_), State::Faulty) | (Ok(TOLD_CODE), _) => Parting::Told,
            (Ok(_), State::Over) | (Ok(0), _) => Parting::Usual,
            (Ok(_), _) => {
                let folder = draft::folder();
                let kept = folder.ok().and_then(|folder| kept_draft(&folder, started));
                Parting::Interrupted(kept)
            }
        }
    }
}

fn kept_draft(folder: &Path, since: SystemTime) -> Option<PathBuf> {
    draft::orphans(folder)
        .into_iter()
        .filter_map(|file| Some((fs::metadata(&file).ok()?.modified().ok()?, file)))
        .filter(|(changed, _)| *changed >= since)
        .max()
        .map(|(_, file)| file)
}

fn process_of(window: HWND) -> io::Result<OwnedHandle> {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(window, &raw mut id) };
    let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    let process = unsafe { OpenProcess(access, 0, id) };
    win::check(!process.is_null())?;
    Ok(unsafe { OwnedHandle::from_raw_handle(process) })
}

fn start_of(process: &OwnedHandle) -> io::Result<SystemTime> {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    let is_known = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &raw mut start,
            &raw mut end,
            &raw mut kernel,
            &raw mut user,
        ) != 0
    };
    win::check(is_known).map(|()| library::system_time(&start))
}

fn exit_code(process: &OwnedHandle) -> io::Result<i32> {
    let mut code = 0;
    unsafe {
        let handle = process.as_raw_handle();
        win::check(WaitForSingleObject(handle, INFINITE) == WAIT_OBJECT_0)?;
        win::check(GetExitCodeProcess(handle, &raw mut code) != 0)?;
    }
    Ok(code as i32)
}

#[cfg(test)]
mod tests {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::ptr::null_mut;

    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    use windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW;

    use super::*;
    use crate::launch::windows_folder;
    use crate::recording::messages::orders_for;
    use crate::win::on_hidden_desktop;

    const CRASH: i32 = 0xC000_0005_u32 as i32;
    const ABORT: i32 = 3;
    const LONGEST_TEST: Duration = Duration::from_hours(1);

    fn recorder() -> Recorder {
        Recorder::new(null_mut(), 0)
    }

    fn parting(exit: io::Result<i32>, state: State) -> Parting {
        let mut recorder = recorder();
        recorder.watch(SystemTime::now(), move || exit);
        assert!(recorder.is_running());
        recorder.state = state;
        let exit = recorder.exits.recv().unwrap();
        let parting = recorder.explain(exit);
        assert!(recorder.started.is_none());
        assert_eq!(recorder.state, State::Waiting);
        parting
    }

    #[test]
    fn only_an_untold_failure_is_an_interruption() {
        for (code, state) in [(0, State::Waiting), (0, State::Over), (CRASH, State::Over)] {
            let parting = parting(Ok(code), state);
            assert!(matches!(parting, Parting::Usual), "{code} {state:?}");
        }
        for (code, state) in [
            (TOLD_CODE, State::Recording),
            (TOLD_CODE, State::Faulty),
            (0, State::Faulty),
            (CRASH, State::Faulty),
        ] {
            let parting = parting(Ok(code), state);
            assert!(matches!(parting, Parting::Told), "{code} {state:?}");
        }
        for (code, state) in [
            (CRASH, State::Recording),
            (CRASH, State::Saving),
            (CRASH, State::Waiting),
            (ABORT, State::Recording),
            (1, State::Paused),
        ] {
            let parting = parting(Ok(code), state);
            let is_interrupted = matches!(parting, Parting::Interrupted(_));
            assert!(is_interrupted, "{code} {state:?}");
        }
        let refused = parting(Err(io::ErrorKind::NotFound.into()), State::Waiting);
        assert!(matches!(refused, Parting::Failed(_)));
    }

    #[test]
    fn newest_draft_of_this_recording_is_offered() {
        let folder = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let write = |name: &str, seconds_ago: u64| {
            let file = folder.path().join(name);
            fs::write(&file, "film").unwrap();
            let changed = now - Duration::from_secs(seconds_ago);
            let opened = fs::OpenOptions::new().write(true).open(&file).unwrap();
            opened.set_modified(changed).unwrap();
            file
        };
        write("old.mp4", 900);
        assert_eq!(
            kept_draft(folder.path(), now - Duration::from_secs(60)),
            None
        );
        write("first.mp4", 30);
        let second = write("second.mp4", 10);
        assert_eq!(
            kept_draft(folder.path(), now - Duration::from_secs(60)),
            Some(second)
        );
        assert_eq!(kept_draft(&folder.path().join("nowhere"), now), None);
    }

    #[test]
    fn finishing_is_ordered_once_and_waits_for_the_end_of_the_recorder() {
        on_hidden_desktop("ScreenshotixFinishTest", || {
            let window = win::create_hidden_window(RECORDER_CLASS, Some(DefWindowProcW)).unwrap();
            let mut recorder = recorder();
            recorder.watch(SystemTime::now(), || {
                thread::sleep(5 * FINISHING_POLL / 2);
                Ok(0)
            });
            assert!(matches!(recorder.finish(), Parting::Usual));
            assert!(recorder.started.is_none());
            assert!(matches!(orders_for(window)[..], [Order::Finish(_)]));
        });
    }

    #[test]
    fn recorder_found_again_is_known_since_its_own_start() {
        on_hidden_desktop("ScreenshotixFoundTest", || {
            win::create_hidden_window(RECORDER_CLASS, Some(DefWindowProcW)).unwrap();
            let found = SystemTime::now();
            thread::sleep(FINISHING_POLL);
            let mut recorder = recorder();
            assert!(recorder.adopt());
            let started = recorder.started.unwrap();
            assert!(started < found);
            assert!(found.duration_since(started).unwrap() < LONGEST_TEST);
        });
    }

    #[test]
    fn exit_code_of_a_foreign_process_is_read() {
        let mut child = Command::new(windows_folder().join(r"System32\cmd.exe"))
            .args(["/c", "exit 7"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let process = unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                child.id(),
            )
        };
        let process = unsafe { OwnedHandle::from_raw_handle(process) };
        assert_eq!(exit_code(&process).unwrap(), 7);
        child.wait().unwrap();
    }
}

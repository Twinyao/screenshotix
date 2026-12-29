mod awake;
pub mod capture;
pub mod compose;
pub mod container;
pub mod director;
pub mod draft;
pub mod encoder;
pub mod gpu;
mod guard;
mod hardware;
mod inbox;
pub mod media;
pub mod messages;
pub mod packet;
pub mod panel;
pub mod plan;
pub mod priority;
mod reception;
mod signal;
mod space;
mod studio;
mod take;
pub mod timeline;
mod video_thread;
mod writer;

use std::io;
use std::mem;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::ptr::null;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::thread::{Builder, JoinHandle};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

use self::guard::Guard;
use self::hardware::{Machine, Offers};
use self::inbox::Message;
use self::messages::{Ending, News, RECORDER_CLASS, TOLD_FAILURE};
use self::panel::{Panel, Remote};
use self::reception::Reception;
use self::studio::{Lines, Place, Studio};
use crate::settings::Settings;
use crate::settings::video::Video;
use crate::texts::Texts;
use crate::win;

const TURN_NAME: &str = r"Local\ScreenshotixRecorder";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Region,
    Window,
    Screen,
    Same,
}

impl Subject {
    pub const ALL: [Self; 4] = [Self::Region, Self::Window, Self::Screen, Self::Same];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|subject| subject.name() == name)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Window => "window",
            Self::Screen => "screen",
            Self::Same => "same",
        }
    }
}

pub fn run(subject: Subject) -> ! {
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    let Some(turn) = take_turn(TURN_NAME) else {
        win::end_process(0);
    };
    let guard = Arc::default();
    let (news, threads) = record(subject, &guard)
        .unwrap_or_else(|error| (News::failed(error.to_string()), Vec::new()));
    guard.rest();
    drop(turn);
    news.tell();
    guard.see_off(&threads);
    win::end_process(match news {
        News::Failed { .. } => TOLD_FAILURE,
        _ => 0,
    })
}

fn take_turn(name: &str) -> Option<OwnedHandle> {
    let name = win::wide(name);
    unsafe {
        let mutex = CreateMutexW(null(), 0, name.as_ptr());
        let is_taken = GetLastError() == ERROR_ALREADY_EXISTS;
        let turn = (!mutex.is_null()).then(|| OwnedHandle::from_raw_handle(mutex));
        turn.filter(|_| !is_taken)
    }
}

fn record(subject: Subject, guard: &Arc<Guard>) -> io::Result<(News, Vec<JoinHandle<()>>)> {
    guard.start()?;
    let texts = Texts::current();
    media::start().map_err(|_| io::Error::other(texts.video.no_compression))?;
    awake::forbid_slowing_down();
    let settings = Settings::load(&Settings::file());
    let place = Place {
        settings: Settings::file(),
        drafts: draft::folder()?,
        file_name: settings.file_name,
    };
    let video = settings.video;
    let (sender, messages) = channel();
    let _reception = Reception::open(RECORDER_CLASS, sender.clone())?;
    let (offers, search) = search_encoders(sender.clone())?;
    let (agent, messenger) = open_line_to_the_agent()?;
    space::watch(place.drafts.clone(), video.folder.clone(), sender.clone())?;
    let (panel, window) = open_panel(subject, video, sender.clone())?;
    let lines = Lines {
        sender,
        messages,
        panel,
        agent,
    };
    let open = |target, video: &Video| Machine::new(target, video, Arc::clone(&offers));
    let (news, mut threads) = Studio::new(place, open, lines, Arc::clone(guard)).run();
    let _ = messenger.join();
    threads.extend([window, search]);
    Ok((news, threads))
}

struct Farewell {
    sender: Sender<Message>,
    fault: String,
}

impl Drop for Farewell {
    fn drop(&mut self) {
        let fault = mem::take(&mut self.fault);
        let _ = self.sender.send(Message::PanelGone(fault));
    }
}

fn open_panel(
    subject: Subject,
    video: Video,
    sender: Sender<Message>,
) -> io::Result<(Remote, JoinHandle<()>)> {
    let (opened, opening) = channel();
    let thread = Builder::new().spawn(move || {
        let mut farewell = Farewell {
            sender: sender.clone(),
            fault: Texts::current().video.ending(Ending::Broken).to_owned(),
        };
        let offered = video.compression.into_iter().collect();
        let report = move |order, at| {
            let _ = sender.send(Message::Panel(order, at));
        };
        match Panel::new(subject, video, offered, report) {
            Ok((panel, remote)) => {
                let _ = opened.send(Ok(remote));
                if let Err(error) = panel.run() {
                    farewell.fault = media::describe(&error);
                }
            }
            Err(error) => {
                let _ = opened.send(Err(error));
            }
        }
    })?;
    let remote = opening.recv().map_err(io::Error::other)??;
    Ok((remote, thread))
}

fn search_encoders(sender: Sender<Message>) -> io::Result<(Offers, JoinHandle<()>)> {
    let offers = Arc::new(OnceLock::new());
    let found = Arc::clone(&offers);
    let thread = Builder::new().spawn(move || {
        let file = encoder::offers_file().map_err(windows_core::Error::from);
        let offers = file.and_then(|file| encoder::offers(&file));
        let offers = offers.unwrap_or_default();
        let offers: Vec<_> = offers.iter().map(|offer| offer.compression).collect();
        let _ = sender.send(Message::Offers(offers.clone()));
        let _ = found.set(offers);
    })?;
    Ok((offers, thread))
}

fn open_line_to_the_agent() -> io::Result<(Sender<News>, JoinHandle<()>)> {
    let (sender, news): (_, Receiver<News>) = channel();
    let thread = Builder::new().spawn(move || {
        for news in news {
            news.send();
        }
    })?;
    Ok((sender, thread))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_recorder_has_its_turn() {
        let name = r"Local\ScreenshotixRecorderTest";
        let first = take_turn(name);
        assert!(first.is_some());
        assert!(take_turn(name).is_none());
        drop(first);
        assert!(take_turn(name).is_some());
    }

    #[test]
    fn panel_that_goes_is_always_told() {
        let (sender, messages) = channel();
        let farewell = Farewell {
            sender,
            fault: "broken".to_owned(),
        };
        let panel = std::thread::spawn(move || {
            let _farewell = farewell;
            panic!("the panel fails");
        });
        assert!(panel.join().is_err());
        let message = messages.recv().unwrap();
        assert!(matches!(message, Message::PanelGone(fault) if fault == "broken"));
    }
}

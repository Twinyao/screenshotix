use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::slice;

use serde::{Deserialize, Serialize};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_APP, WM_COPYDATA,
};

use crate::recording::director::Reason;
use crate::recording::timeline::Moment;
use crate::texts::Texts;
use crate::{NAME, agent, library, win};

pub const RECORDER_CLASS: &str = "ScreenshotixRecorder";
pub const TOLD_FAILURE: u8 = 83;
const TOGGLE_ORDER: u32 = WM_APP + 1;
const PAUSE_ORDER: u32 = WM_APP + 2;
const FINISH_ORDER: u32 = WM_APP + 3;
const REPORT_ORDER: u32 = WM_APP + 4;
const NEWS_MARK: usize = 0x5358_4E57;
const NEWS_LIMIT_MS: u32 = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Toggle(Moment),
    Pause(Moment),
    Finish(Moment),
    Report,
}

impl Order {
    pub fn send(self) -> bool {
        self.send_to(RECORDER_CLASS)
    }

    pub const fn of(message: u32, detail: usize) -> Option<Self> {
        let at = Moment(detail as i64);
        match message {
            TOGGLE_ORDER => Some(Self::Toggle(at)),
            PAUSE_ORDER => Some(Self::Pause(at)),
            FINISH_ORDER => Some(Self::Finish(at)),
            REPORT_ORDER => Some(Self::Report),
            _ => None,
        }
    }

    pub(super) fn send_to(self, class: &str) -> bool {
        let (message, detail) = match self {
            Self::Toggle(at) => (TOGGLE_ORDER, at.0 as usize),
            Self::Pause(at) => (PAUSE_ORDER, at.0 as usize),
            Self::Finish(at) => (FINISH_ORDER, at.0 as usize),
            Self::Report => (REPORT_ORDER, 0),
        };
        win::post(class, message, detail)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ending {
    Asked,
    WindowClosed,
    DiskFull,
    Slept,
    Broken,
}

impl Ending {
    pub const fn is_fault(self) -> bool {
        !matches!(self, Self::Asked)
    }
}

impl From<Reason> for Ending {
    fn from(reason: Reason) -> Self {
        match reason {
            Reason::Asked | Reason::TimeOver => Self::Asked,
            Reason::WindowClosed => Self::WindowClosed,
            Reason::DiskFull => Self::DiskFull,
            Reason::Slept => Self::Slept,
            Reason::Late(_) | Reason::Lost(..) => Self::Broken,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum News {
    Waiting,
    Recording,
    Paused,
    Saving,
    Saved {
        files: Vec<PathBuf>,
        ending: Ending,
        kept: Option<PathBuf>,
    },
    Deleted,
    Cancelled,
    Failed {
        reason: String,
        kept: Option<PathBuf>,
    },
}

impl News {
    pub const fn failed(reason: String) -> Self {
        Self::Failed { reason, kept: None }
    }

    pub fn send(&self) -> bool {
        self.send_to(agent::WINDOW_CLASS)
    }

    pub fn tell(&self) {
        if self.send() || !self.is_fault() {
            return;
        }
        if let Some(text) = self.text_of_a_box() {
            win::warn(&text);
        }
    }

    fn text_of_a_box(&self) -> Option<String> {
        let (title, text) = self.words()?;
        let place = self.kept().map_or_else(String::new, |draft| {
            let kept_in = Texts::current().video.kept_in;
            format!("\n{kept_in}\n{}", draft.display())
        });
        Some(format!("{title}\n{text}{place}"))
    }

    pub const fn is_fault(&self) -> bool {
        match self {
            Self::Saved { ending, kept, .. } => ending.is_fault() || kept.is_some(),
            Self::Failed { .. } => true,
            _ => false,
        }
    }

    pub(crate) fn kept(&self) -> Option<&Path> {
        match self {
            Self::Saved { kept, .. } | Self::Failed { kept, .. } => kept.as_deref(),
            _ => None,
        }
    }

    pub(crate) fn words(&self) -> Option<(&'static str, String)> {
        let texts = Texts::current();
        match self {
            Self::Saved { files, ending, .. } => {
                let names: Vec<String> = files.iter().map(|file| library::name_of(file)).collect();
                let names = names.join("\n");
                let text = if ending.is_fault() {
                    format!("{}: {names}", texts.video.ending(Ending::Asked))
                } else {
                    names
                };
                Some((texts.video.ending(*ending), text))
            }
            Self::Deleted => Some((texts.video.deleted, NAME.to_owned())),
            Self::Failed { reason, .. } => Some((texts.failed, reason.clone())),
            _ => None,
        }
    }

    pub(crate) unsafe fn of(data: &COPYDATASTRUCT) -> Option<Self> {
        if data.dwData != NEWS_MARK || data.lpData.is_null() {
            return None;
        }
        let bytes =
            unsafe { slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
        serde_json::from_slice(bytes).ok()
    }

    fn send_to(&self, class: &str) -> bool {
        let (Some(window), Ok(text)) = (win::find_window(class), serde_json::to_vec(self)) else {
            return false;
        };
        let data = COPYDATASTRUCT {
            dwData: NEWS_MARK,
            cbData: text.len() as u32,
            lpData: text.as_ptr().cast_mut().cast(),
        };
        let place = &raw const data;
        unsafe {
            SendMessageTimeoutW(
                window,
                WM_COPYDATA,
                0,
                place as isize,
                SMTO_ABORTIFHUNG,
                NEWS_LIMIT_MS,
                null_mut(),
            ) != 0
        }
    }
}

#[cfg(test)]
pub(crate) fn orders_for(recorder: windows_sys::Win32::Foundation::HWND) -> Vec<Order> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW};

    let mut message = MSG::default();
    let next = || unsafe {
        let is_there = PeekMessageW(&raw mut message, recorder, WM_APP, u32::MAX, PM_REMOVE) != 0;
        is_there.then(|| Order::of(message.message, message.wParam))
    };
    std::iter::from_fn(next).flatten().collect()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW;

    use super::*;
    use crate::recording::director::{Failure, Part};
    use crate::win::on_hidden_desktop;

    const LISTENER_CLASS: &str = "ScreenshotixMessagesTest";

    thread_local! {
        static HEARD: RefCell<Vec<Option<News>>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "system" fn listen(
        window: HWND,
        message: u32,
        first: WPARAM,
        second: LPARAM,
    ) -> LRESULT {
        if message == WM_COPYDATA {
            let news = unsafe { News::of(&*(second as *const COPYDATASTRUCT)) };
            HEARD.with_borrow_mut(|heard| heard.push(news));
            return 0;
        }
        unsafe { DefWindowProcW(window, message, first, second) }
    }

    #[test]
    fn orders_arrive_with_the_time_of_the_key_press() {
        on_hidden_desktop("ScreenshotixOrdersTest", || {
            let window = win::create_hidden_window(LISTENER_CLASS, Some(listen)).unwrap();
            let at = Moment(i64::MAX - 7);
            let orders = [
                Order::Toggle(at),
                Order::Pause(at),
                Order::Finish(at),
                Order::Report,
            ];
            for order in orders {
                assert!(order.send_to(LISTENER_CLASS));
            }
            assert_eq!(orders_for(window), orders);
            assert!(!Order::Report.send_to("ScreenshotixNobody"));
        });
        assert_eq!(Order::of(WM_APP, 0), None);
    }

    #[test]
    fn news_arrive_with_their_files_and_words() {
        on_hidden_desktop("ScreenshotixNewsTest", || {
            win::create_hidden_window(LISTENER_CLASS, Some(listen)).unwrap();
            let news = [
                News::Waiting,
                News::Recording,
                News::Paused,
                News::Saving,
                News::Saved {
                    files: vec![
                        PathBuf::from(r"D:\Видео\Кошка.mp4"),
                        PathBuf::from(r"D:\Видео\Кошка - 2.mp4"),
                    ],
                    ending: Ending::WindowClosed,
                    kept: Some(PathBuf::from(r"C:\Черновики\Кошка - 3.mp4")),
                },
                News::Deleted,
                News::Cancelled,
                News::failed("Нет «места»".to_owned()),
                News::Failed {
                    reason: "Сбой".to_owned(),
                    kept: Some(PathBuf::from(r"C:\Черновики\Кошка.mp4")),
                },
            ];
            for news in &news {
                assert!(news.send_to(LISTENER_CLASS));
            }
            assert_eq!(HEARD.take(), news.map(Some));
            assert!(!News::Deleted.send_to("ScreenshotixNobody"));
        });
    }

    #[test]
    fn foreign_and_damaged_data_are_not_taken_for_news() {
        let text = serde_json::to_vec(&News::Recording).unwrap();
        let heard = |mark, length| {
            let data = COPYDATASTRUCT {
                dwData: mark,
                cbData: length,
                lpData: text.as_ptr().cast_mut().cast(),
            };
            unsafe { News::of(&data) }
        };
        let length = text.len() as u32;
        assert_eq!(heard(NEWS_MARK, length), Some(News::Recording));
        assert_eq!(heard(NEWS_MARK, length - 1), None);
        assert_eq!(heard(NEWS_MARK, 0), None);
        assert_eq!(heard(1, length), None);
        assert_eq!(unsafe { News::of(&COPYDATASTRUCT::default()) }, None);
    }

    #[test]
    fn end_of_a_video_is_told_with_its_files() {
        let texts = Texts::current();
        let video = &texts.video;
        let folder = PathBuf::from("videos");
        let files = ["Cat.mp4", "Cat - 2.mp4"].map(|name| folder.join(name));
        let saved = |count, ending| News::Saved {
            files: files[..count].to_vec(),
            ending,
            kept: None,
        };
        let success = video.ending(Ending::Asked);
        for (news, is_fault, words) in [
            (
                saved(1, Ending::Asked),
                false,
                Some((success, "Cat.mp4".to_owned())),
            ),
            (
                saved(2, Ending::WindowClosed),
                true,
                Some((
                    video.ending(Ending::WindowClosed),
                    format!("{success}: Cat.mp4\nCat - 2.mp4"),
                )),
            ),
            (
                News::failed("no encoder".to_owned()),
                true,
                Some((texts.failed, "no encoder".to_owned())),
            ),
            (News::Deleted, false, Some((video.deleted, NAME.to_owned()))),
            (News::Cancelled, false, None),
            (News::Saving, false, None),
        ] {
            assert_eq!(news.words(), words);
            assert_eq!(news.is_fault(), is_fault, "{news:?}");
        }
    }

    #[test]
    fn unsaved_part_makes_a_fault_and_is_named_in_the_box() {
        let video = &Texts::current().video;
        let draft = PathBuf::from("drafts").join("Cat.mp4");
        let saved = |kept| News::Saved {
            files: vec![PathBuf::from("Cat - 2.mp4")],
            ending: Ending::Asked,
            kept,
        };
        let whole = saved(None);
        let partly = saved(Some(draft.clone()));
        assert!(!whole.is_fault() && partly.is_fault());
        assert_eq!(partly.kept(), Some(draft.as_path()));
        let text = whole.text_of_a_box().unwrap();
        assert_eq!(
            partly.text_of_a_box().unwrap(),
            format!("{text}\n{}\n{}", video.kept_in, draft.display())
        );
    }

    #[test]
    fn every_reason_of_the_end_has_its_words() {
        for (reason, ending) in [
            (Reason::Asked, Ending::Asked),
            (Reason::TimeOver, Ending::Asked),
            (Reason::WindowClosed, Ending::WindowClosed),
            (Reason::DiskFull, Ending::DiskFull),
            (Reason::Slept, Ending::Slept),
            (Reason::Late(Part::File), Ending::Broken),
            (
                Reason::Lost(Part::Encoder, Failure::Broken(-1)),
                Ending::Broken,
            ),
        ] {
            assert_eq!(Ending::from(reason), ending);
        }
    }
}

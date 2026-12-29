use super::Agent;
use super::recorder::State;
use crate::events::{Event, Source};
use crate::pages::Page;
use crate::recording::Subject;
use crate::settings::{Action, Mode};
use crate::texts::Texts;
use crate::tray::Item;

impl Agent {
    pub(super) fn menu_items(&mut self) -> Vec<Item> {
        let can_start = !self.recorder.is_running() || self.recorder.is_ending();
        let mut items = if self.recorder.is_recording() {
            self.recording_items()
        } else {
            self.shot_items()
        };
        if can_start {
            items.push(self.record_item());
        }
        items.extend(self.common_items());
        items
    }

    fn with_hotkey(&self, title: &str, action: Action) -> String {
        let hotkey = self.settings.hotkeys.get(action);
        hotkey.map_or(title.to_owned(), |hotkey| format!("{title}\t{hotkey}"))
    }

    fn shot_items(&self) -> Vec<Item> {
        let texts = Texts::current();
        let shot = |title: &str, mode| {
            let title = self.with_hotkey(title, Action::Shoot(mode));
            Item::Action(title, Event::ShotRequested(mode, Source::Menu))
        };
        vec![
            shot(texts.take_shot, Mode::Region),
            shot(texts.scrolling_shot, Mode::Scrolling),
        ]
    }

    fn record_item(&self) -> Item {
        let title = Texts::current().video.record;
        Item::Action(
            self.with_hotkey(title, Action::Record),
            Event::RecordingRequested(Subject::Region, Source::Menu),
        )
    }

    fn recording_items(&self) -> Vec<Item> {
        let texts = &Texts::current().video;
        let pause = if self.recorder.state == State::Paused {
            texts.resume
        } else {
            texts.pause
        };
        vec![
            Item::Main(
                self.with_hotkey(texts.stop, Action::Record),
                Event::StopRequested,
            ),
            Item::Action(
                self.with_hotkey(pause, Action::Pause),
                Event::PauseRequested(Source::Menu),
            ),
        ]
    }

    fn common_items(&self) -> [Item; 8] {
        let texts = Texts::current();
        let page = |title: &str, page| Item::Action(title.to_owned(), Event::PageRequested(page));
        [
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
        ]
    }
}

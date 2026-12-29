use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc::channel;
use std::thread;

use tempfile::TempDir;
use windows::Win32::Foundation::E_FAIL;
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

use super::*;
use crate::geometry::Bounds;
use crate::recording::capture::Loss;
use crate::recording::container::recover;
use crate::recording::director::{Opening, Part};
use crate::recording::draft::orphans;
use crate::recording::guard::testing::quick_guard;
use crate::recording::hardware::testing::Stand;
use crate::recording::inbox::Report;
use crate::recording::panel::Notice;
use crate::settings::video::{Countdown, Region};
use crate::texts::Texts;
use crate::win::on_hidden_desktop;

const FPS: u32 = 50;
const PATIENCE: Duration = Duration::from_secs(20);
const FULL: Space = Space {
    drafts: 1_000_000,
    other_drive: None,
};

struct Stage {
    sender: Sender<Message>,
    notices: Receiver<Notice>,
    news: Receiver<News>,
    stand: Stand,
    video: Video,
    place: PathBuf,
}

impl Stage {
    fn send(&self, message: Message) {
        self.sender.send(message).unwrap();
    }

    fn order(&self, order: panel::Order) {
        self.send(Message::Panel(order, Moment::now()));
    }

    fn status(&self, is_wanted: impl Fn(&Status) -> bool) -> Status {
        loop {
            if let Notice::Status(status) = self.notices.recv_timeout(PATIENCE).unwrap()
                && is_wanted(&status)
            {
                return status;
            }
        }
    }

    fn wait_for(&self, state: State) {
        self.status(|status| status.stage == panel::Stage::Running(state));
    }

    fn start(&self) {
        self.start_with(Target::Region(Bounds::sized(0, 0, 640, 480)));
    }

    fn start_with(&self, target: Target) {
        self.order(panel::Order::Start {
            target,
            video: Box::new(self.video.clone()),
        });
    }

    fn record(&self) {
        self.start();
        self.wait_for(State::Recording);
        self.film_more();
    }

    fn film_more(&self) {
        let encoded = || self.stand.state().encoded.len();
        let enough = encoded() + 10;
        while encoded() < enough {
            thread::yield_now();
        }
    }

    fn next_news(&self) -> News {
        self.news.recv_timeout(PATIENCE).unwrap()
    }

    fn drafts(&self) -> usize {
        fs::read_dir(self.place.join("drafts")).map_or(0, Iterator::count)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if thread::panicking() {
            self.send(Message::PanelGone("the test has failed".to_owned()));
        }
    }
}

type Happening = fn(&Stage);

struct End {
    news: News,
    time: Moment,
    place: TempDir,
}

impl End {
    fn files(&self, expected: Ending) -> Vec<PathBuf> {
        let News::Saved {
            files,
            ending,
            kept: None,
        } = &self.news
        else {
            panic!("{:?}", self.news);
        };
        assert_eq!(*ending, expected);
        assert_eq!(count(&self.place.path().join("videos")), files.len());
        files.clone()
    }

    fn assert_empty(&self) {
        assert_eq!(count(&self.place.path().join("videos")), 0);
        assert_eq!(count(&self.place.path().join("drafts")), 0);
    }
}

fn count(folder: &Path) -> usize {
    fs::read_dir(folder).map_or(0, Iterator::count)
}

fn length_of(file: &Path) -> i64 {
    let mut copy = tempfile::tempfile().unwrap();
    io::copy(&mut fs::File::open(file).unwrap(), &mut copy).unwrap();
    recover(copy).unwrap().0
}

fn prepare(
    countdown: Countdown,
    place: &Path,
) -> (Studio<impl FnMut(Target, &Video) -> Stand>, Stage) {
    let video = Video {
        countdown,
        folder: place.join("videos"),
        ..Video::default()
    };
    let (sender, messages) = channel();
    let (panel, notices) = Remote::fake();
    let (agent, news) = channel();
    let stand = Stand::new(FPS);
    let lines = Lines {
        sender: sender.clone(),
        messages,
        panel,
        agent,
    };
    let studio = Studio::new(
        Place {
            settings: place.join("settings.json"),
            drafts: place.join("drafts"),
            file_name: "Clip".to_owned(),
        },
        {
            let stand = stand.clone();
            move |_, _: &Video| stand.when_free()
        },
        lines,
        Arc::default(),
    );
    let stage = Stage {
        sender,
        notices,
        news,
        stand,
        video,
        place: place.to_owned(),
    };
    (studio, stage)
}

impl<E: Equipment, Open: FnMut(Target, &Video) -> E> Studio<Open> {
    fn step(&mut self) {
        let message = self.next_message();
        self.advance(message).unwrap();
    }
}

fn perform(countdown: Countdown, act: impl FnOnce(&Stage) + Send) -> End {
    let place = tempfile::tempdir().unwrap();
    let (studio, stage) = prepare(countdown, place.path());
    let (time, news, threads) = thread::scope(|scope| {
        scope.spawn(move || act(&stage));
        let (news, threads) = studio.run();
        (Moment::now(), news, threads)
    });
    for thread in threads {
        thread.join().unwrap();
    }
    End { news, time, place }
}

fn on_stage(test: fn()) {
    let own_name = thread::current().name().unwrap().replace("::", " ");
    on_hidden_desktop(&own_name, test);
}

#[test]
fn recording_goes_from_the_start_to_the_saved_file() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            assert_eq!(stage.next_news(), News::Recording);
            stage.send(Message::Agent(messages::Order::Report));
            assert_eq!(stage.next_news(), News::Recording);
            stage.order(panel::Order::Stop);
            assert_eq!(stage.next_news(), News::Saving);
        });
        let files = end.files(Ending::Asked);
        assert_eq!(files, [end.place.path().join("videos").join("Clip.mp4")]);
        assert!(length_of(&files[0]) > SECOND / 10);
        assert_eq!(count(&end.place.path().join("drafts")), 0);
    });
}

#[test]
fn cancelled_countdown_leads_back_to_the_choice() {
    on_stage(|| {
        let end = perform(Countdown::Seconds3, |stage| {
            stage.start();
            stage.status(|status| {
                matches!(status.stage, panel::Stage::Running(State::Counting { .. }))
            });
            stage.order(panel::Order::CancelCountdown);
            stage.status(|status| status.stage == panel::Stage::Choosing);
            while stage.drafts() > 0 {
                thread::yield_now();
            }
            stage.start();
            stage.order(panel::Order::SkipCountdown);
            stage.wait_for(State::Recording);
            stage.film_more();
            stage.send(Message::Agent(messages::Order::Toggle(Moment::now())));
            assert_eq!(stage.next_news(), News::Recording);
        });
        assert_eq!(end.files(Ending::Asked).len(), 1);
    });
}

#[test]
fn second_cancelling_does_not_change_a_later_deletion() {
    on_stage(|| {
        let end = perform(Countdown::Seconds3, |stage| {
            stage.start();
            stage.order(panel::Order::CancelCountdown);
            stage.order(panel::Order::CancelCountdown);
            stage.start();
            stage.order(panel::Order::SkipCountdown);
            stage.wait_for(State::Recording);
            stage.order(panel::Order::Delete);
        });
        assert_eq!(end.news, News::Deleted);
        end.assert_empty();
    });
}

#[test]
fn sleep_is_noticed_before_a_message_that_waited_through_it() {
    on_stage(|| {
        let place = tempfile::tempdir().unwrap();
        let (mut studio, stage) = prepare(Countdown::None, place.path());
        stage.start();
        while stage.stand.state().encoded.len() < 10 {
            studio.step();
        }
        studio.sleep = SleepWatch::after_an_hour_asleep(Moment::now());
        stage.send(Message::Agent(messages::Order::Toggle(Moment::now())));
        let (news, _) = studio.run();
        assert!(
            matches!(
                news,
                News::Saved {
                    ending: Ending::Slept,
                    ..
                }
            ),
            "{news:?}"
        );
    });
}

#[test]
fn stop_before_the_next_file_still_saves_the_first_one() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            let draft = stage.place.join("drafts").join("Clip.mp4");
            let mut reading = OpenOptions::new();
            reading
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
            let held = reading.open(draft).unwrap();
            {
                let mut state = stage.stand.state();
                state.refusals = [Loss::DeviceLost; 20].into();
                state.loss = Some(Loss::DeviceLost);
            }
            stage.status(|status| status.warning == Some(Warning::NextFile));
            stage.order(panel::Order::Stop);
            for stages in [
                panel::Stage::Running(State::Finishing),
                panel::Stage::Saving,
            ] {
                let status = stage.status(|status| status.stage == stages);
                assert!(status.bytes > 0);
            }
            drop(held);
            let told = [(); 2].map(|()| stage.next_news());
            assert_eq!(told, [News::Recording, News::Saving]);
        });
        assert_eq!(end.files(Ending::Asked).len(), 1);
    });
}

#[test]
fn saved_file_needs_no_more_space_for_its_copy() {
    on_stage(|| {
        let place = tempfile::tempdir().unwrap();
        let (mut studio, stage) = prepare(Countdown::None, place.path());
        stage.start();
        let mut film_until = |is_enough: &dyn Fn(&Take) -> bool| {
            while !studio.take.as_ref().is_some_and(is_enough) {
                studio.step();
            }
            studio
                .take
                .as_ref()
                .map(|take| (take.unsaved(), take.recorded().1))
        };
        let is_filmed = |take: &Take| stage.stand.state().encoded.len() > 10 && take.unsaved() > 0;
        let (first, _) = film_until(&is_filmed).unwrap();
        stage.stand.state().loss = Some(Loss::DeviceLost);
        let is_second = |take: &Take| {
            let kept = take.kept();
            kept.is_some_and(|draft| draft.ends_with("Clip - 2.mp4"))
        };
        let (unsaved, recorded) = film_until(&is_second).unwrap();
        assert!(recorded - unsaved >= first, "{recorded} {unsaved} {first}");
        stage.order(panel::Order::Delete);
        studio.run();
    });
}

#[test]
fn deleted_recording_leaves_nothing() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            stage.order(panel::Order::Delete);
        });
        assert_eq!(end.news, News::Deleted);
        end.assert_empty();
    });
}

#[test]
fn pause_is_not_undone_by_a_second_pause() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            stage.order(panel::Order::Pause);
            stage.order(panel::Order::Pause);
            stage.wait_for(State::Paused);
            let encoded = stage.stand.state().encoded.len();
            thread::sleep(Duration::from_millis(300));
            assert!(stage.stand.state().encoded.len() <= encoded + 1);
            stage.send(Message::System(Command::Lock, Moment::now()));
            stage.order(panel::Order::Resume);
            stage.wait_for(State::Recording);
            stage.film_more();
            let told = [(); 3].map(|()| stage.next_news());
            assert_eq!(told, [News::Recording, News::Paused, News::Recording]);
            stage.order(panel::Order::Stop);
        });
        end.files(Ending::Asked);
    });
}

#[test]
fn start_again_keeps_only_the_second_recording() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            stage.order(panel::Order::StartAgain);
            stage.wait_for(State::Preparing);
            stage.wait_for(State::Recording);
            stage.film_more();
            let told = [(); 3].map(|()| stage.next_news());
            assert_eq!(told, [News::Recording, News::Waiting, News::Recording]);
            stage.order(panel::Order::Stop);
        });
        let files = end.files(Ending::Asked);
        assert_eq!(files.len(), 1);
        assert_eq!(count(&end.place.path().join("drafts")), 0);
    });
}

#[test]
fn failed_card_leads_to_a_second_file() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            stage.stand.state().loss = Some(Loss::DeviceLost);
            stage.status(|status| status.warning == Some(Warning::NextFile));
            while stage.stand.state().encoders < 2 {
                thread::yield_now();
            }
            stage.film_more();
            stage.order(panel::Order::Stop);
        });
        let files = end.files(Ending::Asked);
        let videos = end.place.path().join("videos");
        assert_eq!(
            files,
            ["Clip.mp4", "Clip - 2.mp4"].map(|name| videos.join(name))
        );
        assert!(files.iter().all(|file| length_of(file) > 0));
    });
}

#[test]
fn unsaved_second_part_is_named_beside_the_saved_first_one() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            stage.stand.state().loss = Some(Loss::DeviceLost);
            let videos = stage.place.join("videos");
            while count(&videos) == 0 || stage.stand.state().encoders < 2 {
                thread::yield_now();
            }
            stage.film_more();
            fs::remove_dir_all(&videos).unwrap();
            fs::write(&videos, "a file").unwrap();
            stage.order(panel::Order::Stop);
        });
        let News::Saved {
            files,
            ending: Ending::Broken,
            kept: Some(draft),
        } = end.news
        else {
            panic!("{:?}", end.news);
        };
        assert_eq!(files, [end.place.path().join("videos").join("Clip.mp4")]);
        assert_eq!(orphans(&end.place.path().join("drafts")), [draft]);
    });
}

#[test]
fn unsaved_first_part_is_named_after_the_second_one_is_deleted() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            let _reader = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(stage.place.join("drafts").join("Clip.mp4"))
                .unwrap();
            stage.stand.state().loss = Some(Loss::DeviceLost);
            stage.status(|status| status.warning == Some(Warning::FileLost));
            stage.order(panel::Order::Delete);
        });
        let News::Failed {
            kept: Some(draft), ..
        } = end.news
        else {
            panic!("{:?}", end.news);
        };
        assert_eq!(orphans(&end.place.path().join("drafts")), [draft]);
    });
}

#[test]
fn end_before_the_first_picture_has_its_own_words() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.stand.state().is_overloaded = true;
            stage.start();
            stage.wait_for(State::Recording);
            stage.order(panel::Order::Stop);
        });
        let words = Texts::current().video.no_pictures;
        assert_eq!(end.news, News::failed(words.to_owned()));
        end.assert_empty();
    });
}

#[test]
fn hanging_director_is_noticed_and_a_waiting_one_is_not() {
    on_stage(|| {
        let place = tempfile::tempdir().unwrap();
        let (mut studio, stage) = prepare(Countdown::None, place.path());
        let (guard, hangs) = quick_guard();
        guard.rest();
        studio.guard = guard;
        let (is_wait_noticed, is_hang_noticed) = thread::scope(|scope| {
            let watching = scope.spawn(move || {
                let longer_than_the_limit = Duration::from_millis(900);
                stage.send(Message::Agent(messages::Order::Report));
                let is_wait_noticed = hangs.recv_timeout(longer_than_the_limit).is_ok();
                let hold = stage.stand.state();
                stage.start();
                let is_hang_noticed = hangs.recv_timeout(PATIENCE).is_ok();
                drop(hold);
                stage.order(panel::Order::Delete);
                (is_wait_noticed, is_hang_noticed)
            });
            studio.run();
            watching.join().unwrap()
        });
        assert!(!is_wait_noticed);
        assert!(is_hang_noticed);
    });
}

#[test]
fn display_may_turn_off_only_during_a_pause() {
    on_stage(|| {
        let place = tempfile::tempdir().unwrap();
        let (mut studio, stage) = prepare(Countdown::None, place.path());
        stage.start();
        for (state, is_held) in [
            (State::Recording, true),
            (State::Paused, false),
            (State::Recording, true),
        ] {
            while studio.state() != Some(state) {
                studio.step();
            }
            assert_eq!(studio.take.as_ref().unwrap().holds_display(), is_held);
            stage.send(Message::Agent(messages::Order::Pause(Moment::now())));
        }
        stage.order(panel::Order::Delete);
        studio.run();
    });
}

#[test]
fn encoder_that_never_starts_is_a_failure_with_its_cause() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.stand.state().refusal = Some(E_FAIL.into());
            stage.start();
        });
        let News::Failed { reason, kept: None } = &end.news else {
            panic!("{:?}", end.news);
        };
        assert!(reason.contains("80004005"), "{reason}");
        end.assert_empty();
    });
}

#[test]
fn window_that_is_already_gone_is_named_as_the_cause() {
    on_stage(|| {
        let closed = Texts::current().video.ending(Ending::WindowClosed);
        let broken = Texts::current().video.ending(Ending::Broken);
        let targets = [
            (Target::Window(1), closed),
            (Target::Screen("gone".to_owned()), broken),
        ];
        for (target, words) in targets {
            let end = perform(Countdown::None, |stage| {
                stage.stand.state().refusals = [Loss::Gone].into();
                stage.start_with(target);
            });
            assert_eq!(end.news, News::failed(words.to_owned()));
            end.assert_empty();
        }
    });
}

#[test]
fn endings_from_outside_save_the_recording_and_are_named() {
    on_stage(|| {
        let endings: [(Happening, Ending); 4] = [
            (
                |stage| stage.stand.state().is_closed = true,
                Ending::WindowClosed,
            ),
            (
                |stage| stage.send(Message::System(Command::Sleep, Moment::now())),
                Ending::Slept,
            ),
            (|stage| stage.send(Message::Space(FULL)), Ending::DiskFull),
            (
                |stage| stage.send(Message::PanelGone("broken".to_owned())),
                Ending::Broken,
            ),
        ];
        for (happen, ending) in endings {
            let end = perform(Countdown::None, |stage| {
                stage.record();
                happen(stage);
            });
            assert_eq!(end.files(ending).len(), 1);
        }
    });
}

#[test]
fn file_without_its_last_piece_is_not_called_whole() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            let report = Report::Saved {
                file: Opening {
                    part: Part::File,
                    number: 0,
                },
                place: stage.place.join("shortened.mp4"),
                loss: Some(Ending::DiskFull),
            };
            stage.send(Message::Part(1, report));
            stage.order(panel::Order::Stop);
        });
        let News::Saved { files, ending, .. } = end.news else {
            panic!("{:?}", end.news);
        };
        assert_eq!((files.len(), ending), (2, Ending::DiskFull));
    });
}

#[test]
fn hanging_encoder_does_not_hold_up_the_end() {
    on_stage(|| {
        let start = Moment::now();
        let end = perform(Countdown::None, |stage| {
            stage.record();
            stage.stand.state().delay = Duration::from_millis(6_500);
            thread::sleep(Duration::from_millis(100));
            stage.order(panel::Order::Stop);
        });
        assert_eq!(end.files(Ending::Asked).len(), 1);
        assert!(end.time.0 - start.0 < 7 * SECOND);
    });
}

#[test]
fn without_a_recording_the_end_is_silent() {
    on_stage(|| {
        let closings: [Happening; 3] = [
            |stage| stage.order(panel::Order::Close),
            |stage| stage.send(Message::Agent(messages::Order::Finish(Moment::now()))),
            |stage| {
                stage.start();
                stage.send(Message::Agent(messages::Order::Finish(Moment::now())));
            },
        ];
        for close in closings {
            let end = perform(Countdown::Seconds3, close);
            assert_eq!(end.news, News::Cancelled);
            end.assert_empty();
        }
        let end = perform(Countdown::None, |stage| {
            stage.send(Message::PanelGone("no windows".to_owned()));
        });
        assert_eq!(end.news, News::failed("no windows".to_owned()));
    });
}

#[test]
fn key_during_the_choice_starts_what_is_chosen() {
    on_stage(|| {
        perform(Countdown::None, |stage| {
            stage.send(Message::Agent(messages::Order::Pause(Moment::now())));
            stage.send(Message::Agent(messages::Order::Toggle(Moment::now())));
            while !matches!(stage.notices.recv_timeout(PATIENCE).unwrap(), Notice::Start) {}
            stage.order(panel::Order::Close);
        });
    });
}

#[test]
fn choices_are_stored_in_the_settings() {
    on_stage(|| {
        let region = Region(Bounds::sized(10, 20, 640, 480));
        let end = perform(Countdown::None, |stage| {
            stage.order(panel::Order::Change(Choice::LastRegion(region)));
            stage.order(panel::Order::Change(Choice::Bitrate(33)));
            stage.order(panel::Order::Close);
        });
        let stored = Settings::load(&end.place.path().join("settings.json")).video;
        assert_eq!((stored.last_region, stored.bitrate), (Some(region), 33));
    });
}

#[test]
fn choice_that_cannot_be_stored_is_told_until_the_next_one_is() {
    on_stage(|| {
        perform(Countdown::None, |stage| {
            let settings = stage.place.join("settings.json");
            fs::create_dir(&settings).unwrap();
            stage.order(panel::Order::Change(Choice::Bitrate(33)));
            stage.status(|status| status.warning == Some(Warning::NotStored));
            fs::remove_dir(&settings).unwrap();
            stage.order(panel::Order::Change(Choice::Bitrate(34)));
            stage.status(|status| status.warning.is_none());
            stage.order(panel::Order::Close);
        });
    });
}

#[test]
fn room_for_the_recording_is_shown_before_and_during_it() {
    on_stage(|| {
        let room = |drafts| {
            Message::Space(Space {
                drafts,
                other_drive: None,
            })
        };
        perform(Countdown::None, |stage| {
            stage.send(room(SPACE_LEFT_FREE + 7));
            stage.status(|status| status.room == 7);
            stage.start();
            stage.wait_for(State::Recording);
            stage.send(room(SPACE_LEFT_FREE + 8));
            stage.status(|status| status.room == 8);
            stage.order(panel::Order::Delete);
        });
    });
}

#[test]
fn draft_of_a_broken_save_is_kept() {
    on_stage(|| {
        let end = perform(Countdown::None, |stage| {
            stage.record();
            let videos = stage.place.join("videos");
            fs::remove_dir(&videos).unwrap();
            fs::write(&videos, "a file").unwrap();
            stage.order(panel::Order::Stop);
        });
        let News::Failed {
            kept: Some(draft), ..
        } = end.news
        else {
            panic!("{:?}", end.news);
        };
        assert_eq!(orphans(&end.place.path().join("drafts")), [draft]);
    });
}

use std::time::SystemTime;

use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

use super::*;
use crate::recording::messages::{Ending, RECORDER_CLASS, TOLD_FAILURE, orders_for};
use crate::recording::timeline::MILLISECOND;
use crate::tray::Item;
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
fn window_asks_for_the_chosen_recording() {
    on_hidden_desktop("ScreenshotixRecordTest", || {
        let agent = Agent::new().unwrap();
        for subject in Subject::ALL {
            assert!(send(Request::Record(subject)));
            let mut message = MSG::default();
            unsafe {
                GetMessageW(&raw mut message, agent.window, 0, 0);
                DispatchMessageW(&raw const message);
            }
            assert!(matches!(
                events::pop(),
                Some(Event::RecordingRequested(chosen, Source::Window)) if chosen == subject
            ));
        }
        unsafe { SendMessageW(agent.window, RECORD_REQUEST, 99, 0) };
        assert!(events::pop().is_none());
    });
}

#[test]
fn every_hotkey_has_its_own_event() {
    let pressed = Moment(7);
    let source = Source::Hotkey(pressed);
    assert_eq!(source.moment(), pressed);
    let event = |action| {
        let id = Action::ALL.iter().position(|known| *known == action);
        hotkey_event(id.unwrap(), pressed).unwrap()
    };
    for mode in Mode::ALL {
        assert!(matches!(
            event(Action::Shoot(mode)),
            Event::ShotRequested(chosen, from) if (chosen, from) == (mode, source)
        ));
    }
    assert!(matches!(
        event(Action::Record),
        Event::RecordingRequested(Subject::Region, from) if from == source
    ));
    assert!(matches!(
        event(Action::RecordSame),
        Event::RecordingRequested(Subject::Same, from) if from == source
    ));
    assert!(matches!(
        event(Action::Pause),
        Event::PauseRequested(from) if from == source
    ));
    assert!(hotkey_event(Action::ALL.len(), pressed).is_none());
}

#[test]
fn key_press_is_timed_when_it_happened_and_not_when_it_is_handled() {
    on_hidden_desktop("ScreenshotixPressTest", || {
        let agent = Agent::new().unwrap();
        let wait = Duration::from_millis(300);
        let id = Action::ALL
            .iter()
            .position(|action| *action == Action::Record);
        let pressed = Moment::now();
        unsafe { PostMessageW(agent.window, WM_HOTKEY, id.unwrap(), 0) };
        thread::sleep(wait);
        let mut message = MSG::default();
        unsafe {
            GetMessageW(&raw mut message, agent.window, WM_HOTKEY, WM_HOTKEY);
            DispatchMessageW(&raw const message);
        }
        let Some(Event::RecordingRequested(Subject::Region, source)) = events::pop() else {
            panic!("the key press is lost");
        };
        let difference = (source.moment().0 - pressed.0).abs();
        assert!(difference < wait.as_millis() as i64 / 2 * MILLISECOND);
    });
}

fn agent_and_recorder() -> (Agent, HWND) {
    let mut agent = Agent::new().unwrap();
    let recorder = win::create_hidden_window(RECORDER_CLASS, Some(DefWindowProcW)).unwrap();
    assert!(agent.recorder.adopt());
    assert_eq!(orders_for(recorder), [Order::Report]);
    (agent, recorder)
}

#[test]
fn recorder_gets_the_orders_and_decides_itself_what_they_mean() {
    on_hidden_desktop("ScreenshotixAdoptTest", || {
        let (mut agent, recorder) = agent_and_recorder();
        let pressed = Moment(7);
        let hotkey = Source::Hotkey(pressed);
        for news in [News::Waiting, News::Recording, News::Paused] {
            agent.hear(news);
            agent.handle(Event::RecordingRequested(Subject::Region, hotkey));
            agent.handle(Event::RecordingRequested(Subject::Same, hotkey));
            assert_eq!(orders_for(recorder), [Order::Toggle(pressed); 2]);

            agent.handle(Event::PauseRequested(hotkey));
            assert_eq!(orders_for(recorder), [Order::Pause(pressed)]);

            agent.handle(Event::StopRequested);
            assert!(matches!(orders_for(recorder)[..], [Order::Finish(at)] if at > pressed));

            for source in [Source::Menu, Source::Window] {
                agent.handle(Event::RecordingRequested(Subject::Window, source));
            }
            assert_eq!(orders_for(recorder), []);
            assert_eq!(agent.next_recording, None);
        }
    });
}

#[test]
fn start_while_the_last_video_is_saved_waits_for_the_end_of_the_recorder() {
    on_hidden_desktop("ScreenshotixNextTest", || {
        let (mut agent, recorder) = agent_and_recorder();
        let pressed = Moment::now();
        let next = NextRecording {
            subject: Subject::Same,
            source: Source::Hotkey(pressed),
            asked: pressed,
        };
        for news in [News::Saving, News::Deleted, News::Cancelled] {
            agent.hear(news);
            agent.handle(Event::RecordingRequested(Subject::Region, Source::Menu));
            agent.handle(Event::RecordingRequested(next.subject, next.source));
            agent.handle(Event::RecorderGone);
            assert_eq!(agent.next_recording, Some(next));
            assert_eq!(orders_for(recorder), []);
        }
        agent.hear(News::Waiting);
        agent.handle(Event::RecorderGone);
        assert_eq!(agent.next_recording, None);
        assert_eq!(orders_for(recorder), [Order::Toggle(pressed)]);
    });
}

#[test]
fn remembered_start_is_dropped_after_a_fault_and_after_a_long_saving() {
    on_hidden_desktop("ScreenshotixDroppedTest", || {
        let (mut agent, recorder) = agent_and_recorder();
        let saved = |ending| News::Saved {
            files: vec![PathBuf::from("video.mp4")],
            ending,
            kept: None,
        };
        let failed = News::failed("no encoder".to_owned());
        for (news, code, waited, is_carried_out) in [
            (saved(Ending::Asked), 0, 0, true),
            (News::Cancelled, 0, 9, true),
            (News::Cancelled, 0, 11, false),
            (saved(Ending::DiskFull), 0, 0, false),
            (failed, TOLD_FAILURE.into(), 0, false),
            (News::Saving, 1, 0, false),
        ] {
            agent.recorder.watch(SystemTime::now(), move || Ok(code));
            agent.hear(news.clone());
            let pressed = Moment(Moment::now().0 - waited * SECOND);
            let source = Source::Hotkey(pressed);
            agent.handle(Event::RecordingRequested(Subject::Region, source));
            let mut message = MSG::default();
            let gone = RECORDER_GONE_MESSAGE;
            unsafe {
                GetMessageW(&raw mut message, agent.window, gone, gone);
                DispatchMessageW(&raw const message);
            }
            agent.handle(events::pop().unwrap());
            let carried_out = [Order::Report, Order::Toggle(pressed)];
            let expected = if is_carried_out {
                &carried_out[..]
            } else {
                &[]
            };
            assert_eq!(orders_for(recorder), expected, "{news:?} {waited}");
            assert_eq!(agent.next_recording, None);
        }
    });
}

fn titles(items: &[Item]) -> Vec<String> {
    let title = |item: &Item| match item {
        Item::Main(title, _) | Item::Action(title, _) => Some(title.clone()),
        _ => None,
    };
    items.iter().filter_map(title).collect()
}

#[test]
fn news_of_the_recorder_change_the_menu() {
    on_hidden_desktop("ScreenshotixMenuTest", || {
        let mut agent = Agent::new().unwrap();
        agent.settings = Settings::default();
        let texts = Texts::current();
        let shot = format!("{}\tPrtScr", texts.take_shot);
        let scrolling = format!("{}\tCtrl+Alt+PrtScr", texts.scrolling_shot);
        let record = format!("{}\tCtrl+Shift+PrtScr", texts.video.record);
        let stop = format!("{}\tCtrl+Shift+PrtScr", texts.video.stop);
        let own_titles = |agent: &mut Agent| {
            let items = agent.menu_items();
            let end = items
                .iter()
                .position(|item| matches!(item, Item::Separator));
            titles(&items[..end.unwrap()])
        };
        let starting = [&*shot, &scrolling, &record];
        assert_eq!(own_titles(&mut agent), starting);

        win::create_hidden_window(RECORDER_CLASS, Some(DefWindowProcW)).unwrap();
        for (news, is_marked, expected) in [
            (News::Waiting, false, &starting[..2]),
            (News::Recording, true, &[&*stop, texts.video.pause]),
            (News::Paused, true, &[&*stop, texts.video.resume]),
            (News::Recording, true, &[&*stop, texts.video.pause]),
            (News::Saving, false, &starting),
            (News::Deleted, false, &starting),
            (News::Cancelled, false, &starting),
        ] {
            assert!(news.send());
            let event = events::pop().unwrap();
            agent.handle(event);
            assert_eq!(agent.recorder.is_recording(), is_marked);
            assert_eq!(own_titles(&mut agent), expected, "{news:?}");
        }
    });
}

#[test]
fn quiet_mode_hides_the_usual_end_of_a_video_but_not_a_fault() {
    on_hidden_desktop("ScreenshotixEndTest", || {
        let mut agent = Agent::new().unwrap();
        let file = PathBuf::from("video.mp4");
        let video = Some(Notified::Video(file.clone()));
        let draft = PathBuf::from("draft.mp4");
        let rest = Some(Notified::Video(draft.clone()));
        for (is_quiet, ending, kept, expected) in [
            (false, Ending::Asked, None, &video),
            (false, Ending::Broken, None, &video),
            (true, Ending::Asked, None, &None),
            (true, Ending::WindowClosed, None, &video),
            (true, Ending::DiskFull, None, &video),
            (true, Ending::Asked, Some(draft.clone()), &rest),
            (true, Ending::Broken, Some(draft.clone()), &rest),
        ] {
            agent.settings.is_quiet = is_quiet;
            agent.notified = None;
            let files = vec![file.clone(), PathBuf::from("video 2.mp4")];
            agent.hear(News::Saved {
                files,
                ending,
                kept,
            });
            assert_eq!(agent.notified, *expected, "{is_quiet} {ending:?}");
        }
        agent.hear(News::Cancelled);
        assert_eq!(agent.notified, rest);
        for kept in [None, Some(draft)] {
            agent.hear(News::Failed {
                reason: "no encoder".to_owned(),
                kept: kept.clone(),
            });
            assert_eq!(agent.notified, kept.map(Notified::Video));
        }
    });
}

#[test]
fn interrupted_recording_leads_to_its_draft() {
    on_hidden_desktop("ScreenshotixInterruptedTest", || {
        let mut agent = Agent::new().unwrap();
        let shot = Some(Notified::Shot(PathBuf::from("shot.png")));
        let draft = PathBuf::from("draft.mp4");
        let failure = Parting::Failed(io::ErrorKind::NotFound.into());
        for (parting, expected) in [
            (Parting::Usual, shot.clone()),
            (
                Parting::Interrupted(Some(draft.clone())),
                Some(Notified::Video(draft)),
            ),
            (Parting::Interrupted(None), None),
            (failure, None),
        ] {
            agent.notified.clone_from(&shot);
            agent.tell_about_parting(parting);
            assert_eq!(agent.notified, expected);
        }
    });
}

#[test]
fn interruption_is_told_also_when_the_agent_ends() {
    let video = &Texts::current().video;
    let words = |parting| result_of(parting).unwrap_err().to_string();
    let nothing = format!("{}\n{}", video.interrupted, video.nothing_recorded);
    assert_eq!(words(Parting::Interrupted(None)), nothing);
    let draft = Parting::Interrupted(Some(PathBuf::from("draft.mp4")));
    assert_eq!(words(draft), format!("{}\ndraft.mp4", video.interrupted));
    for parting in [Parting::Usual, Parting::Told] {
        assert!(result_of(parting).is_ok());
    }
}

#[test]
fn notification_remembers_only_its_own_file() {
    on_hidden_desktop("ScreenshotixNotifyTest", || {
        let mut agent = Agent::new().unwrap();
        agent.settings.is_quiet = false;
        let file = PathBuf::from("shot.png");
        let shot = Notified::Shot(file.clone());
        let cases = [
            (Ok(Report::Saved(file.clone())), Some(shot.clone())),
            (Ok(Report::Cancelled), Some(shot.clone())),
            (Ok(Report::Copied), None),
            (Ok(Report::Saved(file)), Some(shot)),
            (Err(io::ErrorKind::NotFound.into()), None),
        ];
        for (outcome, expected) in cases {
            agent.report(outcome);
            assert_eq!(agent.notified, expected);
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
        for action in Action::ALL {
            agent.settings.hotkeys.set(action, Some(hotkey));
        }
        for is_first in [true, false] {
            agent.notified = Some(Notified::Shot(PathBuf::from("shot.png")));
            agent.register_hotkeys();
            assert_eq!(agent.notified.is_none(), is_first);
            assert_eq!(agent.taken_hotkeys.len(), Action::ALL.len());
        }
    });
}

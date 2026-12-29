use super::*;
use crate::settings::video::{AutomaticStop, Countdown};

const PARTS: [Part; 4] = [Part::Picture, Part::Encoder, Part::Mixer, Part::File];
const BROKEN: Failure = Failure::Broken(-1);

struct Step {
    input: Input,
    awake: i64,
    is_active: bool,
    actions: Vec<Action>,
}

struct Rig {
    director: Director,
    now: Moment,
    opened: Vec<Opening>,
    actions: Vec<Action>,
    steps: Vec<Step>,
}

impl Rig {
    fn new(request: Request) -> Self {
        let now = Moment(1_000 * SECOND);
        let (director, actions) = Director::start(request, now);
        let mut rig = Self {
            director,
            now,
            opened: Vec::new(),
            actions: Vec::new(),
            steps: Vec::new(),
        };
        rig.keep(Input::Tick, &actions);
        rig
    }

    fn recording() -> Self {
        let mut rig = Self::new(request(&[Source::Computer, Source::Microphone]));
        rig.make_ready();
        assert_eq!(rig.director.state(), State::Recording);
        rig
    }

    fn keep(&mut self, input: Input, actions: &[Action]) {
        self.steps.push(Step {
            input,
            awake: self.director.awake,
            is_active: self.director.is_active(),
            actions: actions.to_vec(),
        });
        self.actions.extend(actions);
        self.opened.extend(actions.iter().filter_map(|action| {
            let Action::Open(opening) = action else {
                return None;
            };
            Some(*opening)
        }));
    }

    fn give(&mut self, input: Input) -> Vec<Action> {
        let mut actions = self.director.handle(input, self.now);
        self.keep(input, &actions);
        actions.retain(|action| !matches!(action, Action::Close(_)));
        actions
    }

    fn order(&mut self, command: Command) -> Vec<Action> {
        self.give(Input::Command(command, self.now))
    }

    fn tell(&mut self, event: Event) -> Vec<Action> {
        self.give(Input::Event(event))
    }

    fn last(&self, part: Part) -> Opening {
        let mut opened = self.opened.iter().rev();
        *opened.find(|opening| opening.part == part).unwrap()
    }

    fn lose(&mut self, part: Part, failure: Failure) -> Vec<Action> {
        self.tell(Event::Lost(self.last(part), failure))
    }

    fn is_lost(&self, opening: Opening) -> bool {
        self.steps
            .iter()
            .any(|step| matches!(step.input, Input::Event(Event::Lost(lost, _)) if lost == opening))
    }

    fn make_ready(&mut self) {
        for part in PARTS
            .into_iter()
            .chain([Source::Computer, Source::Microphone].map(Part::Source))
        {
            if self.opened.iter().any(|opening| opening.part == part) {
                self.tell(Event::Ready(self.last(part)));
            }
        }
    }

    fn wait(&mut self, milliseconds: i64) -> Vec<Action> {
        let mut actions = Vec::new();
        for _ in 0..milliseconds / 50 {
            self.now.0 += SECOND / 20;
            actions.extend(self.give(Input::Tick));
        }
        actions
    }

    fn run(&mut self, seconds: i64) {
        let track = if self.director.request.has_picture {
            Track::Video
        } else {
            Track::Audio
        };
        for _ in 0..seconds {
            self.wait(1_000);
            self.tell(Event::Written(self.last(Part::File), track));
        }
    }

    fn drain(&mut self) -> Vec<Action> {
        self.tell(Event::Drained(self.last(Part::Encoder)));
        self.tell(Event::Drained(self.last(Part::Mixer)))
    }

    fn finish(&mut self) -> Vec<Action> {
        self.drain();
        self.tell(Event::Saved(self.last(Part::File)))
    }
}

fn request(sources: &[Source]) -> Request {
    Request {
        has_picture: true,
        sources: sources.to_vec(),
        countdown: 0,
        limit: None,
    }
}

const fn seconds(number: i64) -> MediaTime {
    MediaTime(number * SECOND)
}

fn parts_opened(actions: &[Action]) -> Vec<Part> {
    actions
        .iter()
        .filter_map(|action| match action {
            Action::Open(opening) => Some(opening.part),
            _ => None,
        })
        .collect()
}

#[test]
fn request_takes_the_stored_choices() {
    let mut video = Video::default();
    assert_eq!(
        Request::new(&video, true),
        Request {
            has_picture: true,
            sources: vec![Source::Computer],
            countdown: 3 * SECOND,
            limit: None,
        }
    );
    video.computer.is_on = false;
    video.microphone.is_on = true;
    video.camera.is_on = true;
    video.countdown = Countdown::None;
    video.automatic_stop = AutomaticStop::Minutes15;
    let with_picture = Request::new(&video, true);
    assert_eq!(with_picture.sources, [Source::Microphone, Source::Camera]);
    assert_eq!(with_picture.countdown, 0);
    assert_eq!(with_picture.limit, Some(seconds(900)));
    assert_eq!(Request::new(&video, false).sources, [Source::Microphone]);
}

#[test]
fn everything_opens_during_the_countdown_and_begins_at_its_end() {
    let mut rig = Rig::new(Request {
        countdown: 3 * SECOND,
        ..request(&[Source::Computer])
    });
    let zero = Moment(rig.now.0 + 3 * SECOND);
    assert_eq!(rig.director.state(), State::Counting { zero });
    assert_eq!(rig.opened.len(), 5);
    rig.make_ready();
    assert_eq!(rig.wait(2_950), []);
    assert_eq!(rig.wait(50), [Action::Begin(zero)]);
    assert_eq!(rig.director.state(), State::Recording);
}

#[test]
fn skipped_countdown_begins_as_soon_as_all_is_ready() {
    let mut rig = Rig::new(Request {
        countdown: 10 * SECOND,
        ..request(&[])
    });
    rig.order(Command::Skip);
    assert_eq!(rig.director.state(), State::Preparing);
    rig.wait(200);
    rig.make_ready();
    assert_eq!(rig.actions.last(), Some(&Action::Begin(rig.now)));
}

#[test]
fn silent_sound_delays_the_start_only_shortly_and_a_camera_never() {
    let mut rig = Rig::new(request(&[Source::Computer, Source::Camera]));
    for part in PARTS {
        assert_eq!(rig.tell(Event::Ready(rig.last(part))), []);
    }
    assert_eq!(rig.wait(450), []);
    assert_eq!(rig.wait(50), [Action::Begin(rig.now)]);

    let mut rig = Rig::new(request(&[Source::Camera]));
    rig.make_ready();
    assert_eq!(rig.director.state(), State::Recording);
}

#[test]
fn start_that_hangs_or_breaks_ends_with_the_reason() {
    let mut rig = Rig::new(request(&[]));
    for part in [Part::Picture, Part::Mixer, Part::File] {
        rig.tell(Event::Ready(rig.last(part)));
    }
    let file = rig.last(Part::File);
    assert_eq!(
        rig.wait(15_000),
        [
            Action::Discard(file),
            Action::Quit(Outcome::Failed(Reason::Late(Part::Encoder)))
        ]
    );
    assert_eq!(rig.director.state(), State::Failed);

    for part in PARTS {
        let mut rig = Rig::new(Request {
            countdown: 3 * SECOND,
            ..request(&[])
        });
        let file = rig.last(Part::File);
        assert_eq!(
            rig.lose(part, BROKEN),
            [
                Action::Discard(file),
                Action::Quit(Outcome::Failed(Reason::Lost(part, BROKEN)))
            ]
        );
    }
}

#[test]
fn end_is_the_moment_of_the_key_and_the_file_waits_for_every_track() {
    let mut rig = Rig::recording();
    rig.run(3);
    let pressed = rig.now;
    rig.now.0 += SECOND / 10;
    let stop = Input::Command(Command::Toggle, pressed);
    assert_eq!(rig.give(stop), [Action::End(pressed)]);
    assert_eq!(rig.director.state(), State::Finishing);
    assert_eq!(rig.tell(Event::Drained(rig.last(Part::Encoder))), []);
    let file = rig.last(Part::File);
    assert_eq!(
        rig.tell(Event::Drained(rig.last(Part::Mixer))),
        [Action::Save(file, seconds(3))]
    );
    assert_eq!(rig.order(Command::Delete), []);
    assert_eq!(
        rig.tell(Event::Saved(file)),
        [Action::Quit(Outcome::Saved(Reason::Asked))]
    );
    assert_eq!(rig.director.state(), State::Done);
    assert_eq!(rig.wait(60_000), []);
}

#[test]
fn pause_is_left_out_and_can_be_stopped() {
    let mut rig = Rig::recording();
    rig.run(2);
    assert_eq!(rig.order(Command::Pause), [Action::Pause(rig.now)]);
    assert_eq!(rig.wait(600_000), []);
    assert_eq!(rig.order(Command::Pause), [Action::Resume(rig.now)]);
    rig.run(1);
    rig.order(Command::Pause);
    rig.wait(1_000);
    assert_eq!(rig.order(Command::Stop), [Action::End(rig.now)]);
    let file = rig.last(Part::File);
    assert_eq!(rig.drain(), [Action::Save(file, seconds(3))]);
}

#[test]
fn locked_computer_pauses_and_never_resumes_by_itself() {
    let mut rig = Rig::recording();
    rig.run(1);
    assert_eq!(rig.order(Command::Lock), [Action::Pause(rig.now)]);
    assert_eq!(rig.order(Command::Lock), []);
    assert_eq!(rig.director.state(), State::Paused);
}

#[test]
fn pause_before_the_start_is_seen_and_counts_down_anew() {
    for command in [Command::Pause, Command::Lock] {
        let mut rig = Rig::new(Request {
            countdown: 3 * SECOND,
            ..request(&[])
        });
        rig.wait(2_000);
        assert_eq!(rig.order(command), []);
        assert_eq!(rig.director.state(), State::Paused);
        assert_eq!(rig.wait(60_000), []);
        rig.make_ready();
        assert_eq!(rig.order(Command::Pause), []);
        assert_eq!(rig.wait(2_950), []);
        assert_eq!(rig.wait(50), [Action::Begin(rig.now)]);
    }
}

#[test]
fn time_of_a_pause_before_the_start_is_no_delay_of_the_start() {
    let mut rig = Rig::new(request(&[]));
    rig.order(Command::Pause);
    rig.wait(60_000);
    assert_eq!(rig.order(Command::Pause), []);
    assert_eq!(rig.wait(14_950), []);
    rig.make_ready();
    assert_eq!(rig.director.state(), State::Recording);
}

#[test]
fn time_limit_begins_anew_after_starting_again() {
    let mut rig = Rig::new(Request {
        limit: Some(seconds(20)),
        ..request(&[])
    });
    rig.make_ready();
    rig.run(3);
    rig.lose(Part::Encoder, BROKEN);
    rig.make_ready();
    rig.run(12);
    rig.order(Command::Restart);
    rig.make_ready();
    rig.run(20);
    let file = rig.last(Part::File);
    assert_eq!(rig.drain(), [Action::Save(file, seconds(20))]);
}

#[test]
fn stop_before_the_first_picture_leaves_no_file() {
    for command in [Command::Toggle, Command::Delete] {
        let mut rig = Rig::new(Request {
            countdown: 3 * SECOND,
            ..request(&[])
        });
        let file = rig.last(Part::File);
        assert_eq!(
            rig.order(command),
            [Action::Discard(file), Action::Quit(Outcome::Dropped)]
        );
        assert_eq!(rig.director.state(), State::Done);
    }
    let mut rig = Rig::recording();
    let file = rig.last(Part::File);
    assert_eq!(
        rig.order(Command::Toggle),
        [
            Action::End(rig.now),
            Action::Discard(file),
            Action::Quit(Outcome::Dropped)
        ]
    );
}

#[test]
fn deleting_waits_for_nothing() {
    let mut rig = Rig::recording();
    rig.run(5);
    let file = rig.last(Part::File);
    assert_eq!(
        rig.order(Command::Delete),
        [
            Action::End(rig.now),
            Action::Discard(file),
            Action::Quit(Outcome::Dropped)
        ]
    );
}

#[test]
fn starting_again_counts_down_and_ignores_the_old_file() {
    let mut rig = Rig::new(Request {
        countdown: 3 * SECOND,
        ..request(&[Source::Computer])
    });
    rig.make_ready();
    rig.wait(3_000);
    rig.run(4);
    let (old_file, old_encoder) = (rig.last(Part::File), rig.last(Part::Encoder));
    let actions = rig.order(Command::Restart);
    assert_eq!(
        actions[..2],
        [Action::End(rig.now), Action::Discard(old_file)]
    );
    assert_eq!(
        parts_opened(&actions),
        [Part::Encoder, Part::Mixer, Part::File]
    );
    assert!(matches!(rig.director.state(), State::Counting { .. }));
    for stale in [
        Event::Lost(old_encoder, BROKEN),
        Event::Lost(old_file, BROKEN),
        Event::Saved(old_file),
    ] {
        assert_eq!(rig.tell(stale), []);
    }
    rig.make_ready();
    assert_eq!(rig.wait(3_000), [Action::Begin(rig.now)]);
    rig.run(1);
    rig.order(Command::Stop);
    let file = rig.last(Part::File);
    assert_eq!(rig.drain(), [Action::Save(file, seconds(1))]);
}

#[test]
fn events_from_outside_end_the_recording_and_keep_it() {
    for (command, reason) in [
        (Command::Sleep, Reason::Slept),
        (Command::WindowClosed, Reason::WindowClosed),
        (Command::DiskFull, Reason::DiskFull),
    ] {
        for is_paused in [false, true] {
            let mut rig = Rig::recording();
            rig.run(2);
            if is_paused {
                rig.order(Command::Pause);
            }
            rig.order(command);
            assert_eq!(rig.finish(), [Action::Quit(Outcome::Saved(reason))]);
        }
        let mut rig = Rig::new(request(&[]));
        rig.order(command);
        let failed = Action::Quit(Outcome::Failed(reason));
        assert_eq!(rig.actions.last(), Some(&failed));
    }
}

#[test]
fn time_asleep_is_neither_recorded_nor_counted_as_a_delay() {
    let mut rig = Rig::recording();
    rig.run(2);
    let asleep = rig.now;
    rig.now.0 += 8 * 3_600 * SECOND;
    let sleep = Input::Command(Command::Sleep, asleep);
    assert_eq!(rig.give(sleep), [Action::End(asleep)]);
    let file = rig.last(Part::File);
    assert_eq!(rig.drain(), [Action::Save(file, seconds(2))]);
    rig.now.0 += 8 * 3_600 * SECOND;
    assert_eq!(rig.give(Input::Tick), []);
    assert_eq!(
        rig.tell(Event::Saved(file)),
        [Action::Quit(Outcome::Saved(Reason::Slept))]
    );
}

#[test]
fn automatic_stop_is_exact_and_leaves_pauses_out() {
    let limited = Request {
        limit: Some(seconds(900)),
        ..request(&[])
    };
    let mut rig = Rig::new(limited);
    rig.make_ready();
    let start = rig.now;
    rig.run(600);
    rig.order(Command::Pause);
    rig.wait(120_000);
    rig.order(Command::Pause);
    rig.run(299);
    rig.now.0 += SECOND + 70_000;
    let end = Moment(start.0 + 1_020 * SECOND);
    assert_eq!(rig.give(Input::Tick), [Action::End(end)]);
    let file = rig.last(Part::File);
    assert_eq!(rig.drain(), [Action::Save(file, seconds(900))]);
    assert_eq!(
        rig.tell(Event::Saved(file)),
        [Action::Quit(Outcome::Saved(Reason::TimeOver))]
    );
}

#[test]
fn lost_sound_is_reported_once_and_opened_until_it_is_back() {
    let microphone = Part::Source(Source::Microphone);
    let warning = |failure| Action::Warn(Warning::SourceLost(Source::Microphone, failure));
    let mut rig = Rig::recording();
    rig.run(1);
    assert_eq!(
        rig.lose(microphone, Failure::Gone),
        [warning(Failure::Gone)]
    );
    assert_eq!(rig.wait(2_950), []);
    assert_eq!(parts_opened(&rig.wait(50)), [microphone]);
    assert_eq!(rig.lose(microphone, Failure::Gone), []);
    assert_eq!(parts_opened(&rig.tell(Event::DevicesChanged)), [microphone]);
    assert_eq!(
        rig.tell(Event::Ready(rig.last(microphone))),
        [Action::Restored(rig.last(microphone))]
    );
    assert_eq!(rig.director.state(), State::Recording);
}

#[test]
fn source_that_stays_away_is_opened_ever_more_rarely() {
    let microphone = Part::Source(Source::Microphone);
    let mut rig = Rig::recording();
    let fail_and_come_back_after = |rig: &mut Rig, distance: i64| {
        rig.lose(microphone, Failure::Gone);
        let failed = rig.last(microphone);
        rig.run(distance - 1);
        rig.wait(950);
        assert_eq!(rig.last(microphone), failed);
        assert_eq!(parts_opened(&rig.wait(50)), [microphone]);
    };
    for distance in [3, 10, 30, 60, 60] {
        fail_and_come_back_after(&mut rig, distance);
    }
    rig.lose(microphone, Failure::Gone);
    assert_eq!(parts_opened(&rig.tell(Event::DevicesChanged)), [microphone]);
    for distance in [3, 10] {
        fail_and_come_back_after(&mut rig, distance);
    }
    rig.tell(Event::Ready(rig.last(microphone)));
    fail_and_come_back_after(&mut rig, 3);
}

#[test]
fn changing_failures_of_a_source_are_told_once_but_a_prohibition_always() {
    let microphone = Part::Source(Source::Microphone);
    let warning = |failure| Action::Warn(Warning::SourceLost(Source::Microphone, failure));
    let mut rig = Rig::recording();
    assert_eq!(
        rig.lose(microphone, Failure::Gone),
        [warning(Failure::Gone)]
    );
    for failure in [Failure::Busy, Failure::Gone, BROKEN, Failure::Silent] {
        rig.tell(Event::DevicesChanged);
        assert_eq!(rig.lose(microphone, failure), []);
    }
    rig.tell(Event::DevicesChanged);
    assert_eq!(
        rig.lose(microphone, Failure::Forbidden),
        [warning(Failure::Forbidden)]
    );
    rig.order(Command::TurnOn(Source::Microphone));
    assert_eq!(
        rig.lose(microphone, Failure::Busy),
        [warning(Failure::Busy)]
    );
}

#[test]
fn source_that_never_answers_is_told_and_opened_again() {
    let microphone = Part::Source(Source::Microphone);
    let silent = Action::Warn(Warning::SourceLost(Source::Microphone, Failure::Silent));
    let mut rig = Rig::new(request(&[Source::Microphone]));
    for part in PARTS {
        rig.tell(Event::Ready(rig.last(part)));
    }
    let first = rig.last(microphone);
    assert_eq!(rig.wait(500), [Action::Begin(rig.now)]);
    rig.run(4);
    assert_eq!(rig.wait(500), [silent]);
    assert_eq!(rig.wait(2_950), []);
    assert_eq!(rig.wait(50), [Action::Open(rig.last(microphone))]);
    assert_eq!(rig.tell(Event::Ready(first)), []);
    rig.run(5);
    assert_eq!(parts_opened(&rig.tell(Event::DevicesChanged)), [microphone]);
    rig.run(6);
    assert_eq!(
        rig.tell(Event::Ready(rig.last(microphone))),
        [Action::Restored(rig.last(microphone))]
    );
    rig.run(60);
    let told = |action: &&Action| matches!(action, Action::Warn(_));
    assert_eq!(rig.actions.iter().filter(told).count(), 1);
}

#[test]
fn reopening_that_hangs_is_given_up_without_a_second_warning() {
    let microphone = Part::Source(Source::Microphone);
    let mut rig = Rig::recording();
    rig.lose(microphone, Failure::Gone);
    rig.run(3);
    let hanging = rig.last(microphone);
    rig.run(14);
    assert_eq!(rig.last(microphone), hanging);
    rig.run(1);
    assert_ne!(rig.last(microphone), hanging);
    rig.lose(microphone, Failure::Gone);
    let warnings: Vec<&Action> = rig
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Warn(_)))
        .collect();
    let gone = Warning::SourceLost(Source::Microphone, Failure::Gone);
    assert_eq!(warnings, [&Action::Warn(gone)]);
}

#[test]
fn camera_that_never_answers_is_told_and_may_still_come() {
    let camera = Part::Source(Source::Camera);
    let mut rig = Rig::new(request(&[Source::Camera]));
    rig.make_ready();
    rig.run(4);
    let silent = Warning::SourceLost(Source::Camera, Failure::Silent);
    assert_eq!(rig.wait(1_000), [Action::Warn(silent)]);
    rig.run(60);
    assert_eq!(rig.tell(Event::DevicesChanged), []);
    assert_eq!(
        rig.tell(Event::Ready(rig.last(camera))),
        [Action::Restored(rig.last(camera))]
    );
}

#[test]
fn source_that_failed_before_does_not_delay_the_start_again() {
    let microphone = Part::Source(Source::Microphone);
    let mut rig = Rig::new(request(&[Source::Microphone]));
    rig.lose(microphone, Failure::Gone);
    assert_eq!(parts_opened(&rig.wait(3_000)), [microphone]);
    rig.make_ready();
    assert_eq!(rig.director.state(), State::Recording);

    let mut rig = Rig::new(request(&[Source::Microphone]));
    rig.lose(microphone, Failure::Gone);
    rig.wait(3_000);
    for part in PARTS {
        rig.tell(Event::Ready(rig.last(part)));
    }
    assert_eq!(rig.director.state(), State::Recording);
}

#[test]
fn forbidden_sound_and_lost_camera_wait_for_the_user() {
    for (source, failure) in [
        (Source::Microphone, Failure::Forbidden),
        (Source::Camera, Failure::Busy),
    ] {
        let mut rig = Rig::new(request(&[source]));
        rig.make_ready();
        rig.run(1);
        let warning = [Action::Warn(Warning::SourceLost(source, failure))];
        assert_eq!(rig.lose(Part::Source(source), failure), warning);
        assert_eq!(rig.tell(Event::DevicesChanged), []);
        assert_eq!(rig.wait(4_000), []);
        assert_eq!(
            parts_opened(&rig.order(Command::TurnOn(source))),
            [Part::Source(source)]
        );
        assert_eq!(rig.lose(Part::Source(source), failure), warning);
    }
}

#[test]
fn sources_change_while_recording() {
    let mut rig = Rig::new(request(&[]));
    rig.make_ready();
    rig.order(Command::TurnOn(Source::Microphone));
    let first = rig.last(Part::Source(Source::Microphone));
    rig.order(Command::TurnOn(Source::Microphone));
    let second = rig.last(Part::Source(Source::Microphone));
    assert_ne!(first, second);
    assert!(rig.actions.contains(&Action::Close(first)));
    assert_eq!(rig.tell(Event::Lost(first, Failure::Gone)), []);
    rig.order(Command::TurnOff(Source::Microphone));
    assert_eq!(rig.actions.last(), Some(&Action::Close(second)));
    assert_eq!(rig.order(Command::TurnOff(Source::Microphone)), []);
    assert_eq!(rig.tell(Event::Lost(second, Failure::Gone)), []);
}

#[test]
fn changed_screen_is_captured_again() {
    let mut rig = Rig::recording();
    rig.run(1);
    assert_eq!(
        parts_opened(&rig.lose(Part::Picture, BROKEN)),
        [Part::Picture]
    );
    assert_eq!(rig.lose(Part::Picture, BROKEN), []);
    assert_eq!(parts_opened(&rig.wait(500)), [Part::Picture]);
    rig.tell(Event::Ready(rig.last(Part::Picture)));
    rig.run(20);
    assert_eq!(rig.director.state(), State::Recording);
}

#[test]
fn flickering_screen_is_opened_with_pauses_and_not_for_ever() {
    let mut rig = Rig::recording();
    rig.run(1);
    assert_eq!(
        parts_opened(&rig.lose(Part::Picture, Failure::Gone)),
        [Part::Picture]
    );
    for _ in 0..9 {
        rig.tell(Event::Ready(rig.last(Part::Picture)));
        assert_eq!(rig.lose(Part::Picture, Failure::Gone), []);
        assert_eq!(rig.wait(450), []);
        assert_eq!(parts_opened(&rig.wait(50)), [Part::Picture]);
        rig.tell(Event::Written(rig.last(Part::File), Track::Video));
    }
    rig.tell(Event::Ready(rig.last(Part::Picture)));
    rig.lose(Part::Picture, Failure::Gone);
    assert_eq!(rig.wait(450), []);
    assert_eq!(rig.wait(50).last(), Some(&Action::End(rig.now)));
    let reason = Reason::Lost(Part::Picture, Failure::Gone);
    assert_eq!(rig.finish(), [Action::Quit(Outcome::Saved(reason))]);
}

#[test]
fn screen_or_encoder_lost_during_the_countdown_may_come_back() {
    for part in [Part::Picture, Part::Encoder] {
        let counting = Request {
            countdown: 10 * SECOND,
            ..request(&[])
        };
        let mut rig = Rig::new(counting.clone());
        rig.make_ready();
        rig.wait(3_000);
        assert_eq!(parts_opened(&rig.lose(part, Failure::Gone)), [part]);
        assert_eq!(rig.lose(part, Failure::Gone), []);
        assert_eq!(parts_opened(&rig.wait(500)), [part]);
        rig.make_ready();
        rig.wait(6_500);
        assert_eq!(rig.director.state(), State::Recording);

        let mut rig = Rig::new(counting);
        rig.make_ready();
        rig.lose(part, Failure::Gone);
        rig.lose(part, Failure::Gone);
        rig.wait(14_950);
        assert_eq!(rig.director.state(), State::Preparing);
        let failed = Action::Quit(Outcome::Failed(Reason::Lost(part, Failure::Gone)));
        assert_eq!(rig.wait(50).last(), Some(&failed));
    }
}

#[test]
fn missing_screen_ends_the_recording_after_five_seconds_but_not_a_pause() {
    let mut rig = Rig::recording();
    rig.run(1);
    rig.order(Command::Pause);
    rig.lose(Part::Picture, Failure::Gone);
    rig.wait(60_000);
    assert_eq!(rig.director.state(), State::Paused);
    rig.order(Command::Pause);
    rig.run(4);
    assert_eq!(rig.director.state(), State::Recording);
    rig.run(1);
    assert_eq!(rig.director.state(), State::Finishing);
    let reason = Reason::Lost(Part::Picture, Failure::Gone);
    assert_eq!(rig.finish(), [Action::Quit(Outcome::Saved(reason))]);
}

#[test]
fn failed_graphics_card_saves_the_file_and_goes_on_in_the_next() {
    let mut rig = Rig::recording();
    rig.run(3);
    let (first, mixer) = (rig.last(Part::File), rig.last(Part::Mixer));
    let actions = rig.lose(Part::Encoder, Failure::Silent);
    assert_eq!(
        actions[..2],
        [
            Action::End(rig.now),
            Action::Warn(Warning::NextFile(Failure::Silent))
        ]
    );
    assert_eq!(parts_opened(&actions), PARTS);
    assert_eq!(rig.director.state(), State::Preparing);
    assert_eq!(
        rig.tell(Event::Drained(mixer)),
        [Action::Save(first, seconds(3))]
    );

    rig.lose(Part::Encoder, BROKEN);
    assert_eq!(parts_opened(&rig.wait(500)), [Part::Encoder]);
    rig.make_ready();
    assert_eq!(rig.actions.last(), Some(&Action::Begin(rig.now)));
    rig.tell(Event::Saved(first));
    rig.run(2);
    rig.order(Command::Stop);
    let second = rig.last(Part::File);
    assert_ne!(first, second);
    assert_eq!(rig.drain(), [Action::Save(second, seconds(2))]);
    assert_eq!(
        rig.tell(Event::Saved(second)),
        [Action::Quit(Outcome::Saved(Reason::Asked))]
    );
}

#[test]
fn first_file_waits_for_its_own_mixer_but_not_for_ever() {
    let mut rig = Rig::recording();
    rig.run(3);
    let first = rig.last(Part::File);
    rig.lose(Part::Encoder, BROKEN);
    rig.make_ready();
    assert_eq!(rig.director.state(), State::Recording);
    rig.tell(Event::Drained(rig.last(Part::Mixer)));
    assert_eq!(rig.wait(4_950), []);
    let actions = rig.wait(50);
    assert!(actions.contains(&Action::Save(first, seconds(3))));
}

#[test]
fn unsaved_first_file_is_told_at_once_and_spoils_nothing() {
    let reason = Reason::Lost(Part::File, BROKEN);
    for is_draining in [false, true] {
        let mut rig = Rig::recording();
        rig.run(3);
        let (first, mixer) = (rig.last(Part::File), rig.last(Part::Mixer));
        rig.lose(Part::Encoder, BROKEN);
        if !is_draining {
            rig.tell(Event::Drained(mixer));
        }
        rig.make_ready();
        assert_eq!(
            rig.tell(Event::Lost(first, BROKEN)),
            [Action::Warn(Warning::FileLost(first, reason))]
        );
        rig.run(60);
        rig.order(Command::Stop);
        assert_eq!(rig.finish(), [Action::Quit(Outcome::Saved(Reason::Asked))]);
    }
}

#[test]
fn first_file_that_is_saved_late_counts_as_saved() {
    let mut rig = Rig::recording();
    rig.run(3);
    let (first, mixer) = (rig.last(Part::File), rig.last(Part::Mixer));
    rig.lose(Part::Encoder, BROKEN);
    rig.tell(Event::Drained(mixer));
    rig.make_ready();
    rig.run(49);
    assert_eq!(
        rig.wait(1_000),
        [Action::Warn(Warning::FileLost(
            first,
            Reason::Late(Part::File)
        ))]
    );
    assert_eq!(rig.tell(Event::Saved(first)), [Action::Restored(first)]);
    assert_eq!(rig.tell(Event::Saved(first)), []);
    rig.run(1);
    rig.order(Command::Stop);
    assert_eq!(rig.finish(), [Action::Quit(Outcome::Saved(Reason::Asked))]);
}

#[test]
fn unsaved_first_file_is_the_outcome_when_no_other_follows() {
    let mut rig = Rig::recording();
    rig.run(3);
    let first = rig.last(Part::File);
    rig.lose(Part::Encoder, BROKEN);
    rig.tell(Event::Lost(first, BROKEN));
    let reason = Reason::Lost(Part::File, BROKEN);
    let failed = Action::Quit(Outcome::Failed(reason));
    assert_eq!(rig.order(Command::Stop).last(), Some(&failed));
}

#[test]
fn deleting_the_next_file_leaves_the_first_one_saved() {
    let mut rig = Rig::recording();
    rig.run(3);
    let first = rig.last(Part::File);
    rig.lose(Part::Encoder, BROKEN);
    rig.make_ready();
    rig.run(6);
    rig.tell(Event::Saved(first));
    let second = rig.last(Part::File);
    assert_eq!(
        rig.order(Command::Delete),
        [
            Action::End(rig.now),
            Action::Discard(second),
            Action::Quit(Outcome::Dropped)
        ]
    );
}

#[test]
fn failed_new_start_after_a_next_file_tells_that_the_first_one_is_saved() {
    let mut rig = Rig::recording();
    rig.run(3);
    let first = rig.last(Part::File);
    rig.lose(Part::Encoder, BROKEN);
    rig.make_ready();
    rig.run(6);
    rig.tell(Event::Saved(first));
    rig.order(Command::Restart);
    let reason = Reason::Lost(Part::File, BROKEN);
    let failed = Action::Quit(Outcome::Failed(reason));
    assert_eq!(rig.lose(Part::File, BROKEN).last(), Some(&failed));
}

#[test]
fn next_file_keeps_the_pause_and_the_time_limit() {
    let mut rig = Rig::new(Request {
        limit: Some(seconds(20)),
        ..request(&[])
    });
    rig.make_ready();
    rig.run(15);
    rig.order(Command::Pause);
    rig.lose(Part::Encoder, BROKEN);
    assert_eq!(rig.director.state(), State::Paused);
    rig.wait(600_000);
    assert_eq!(rig.director.state(), State::Paused);
    rig.make_ready();
    assert_eq!(rig.order(Command::Pause), [Action::Begin(rig.now)]);
    rig.run(4);
    assert_eq!(rig.director.state(), State::Recording);
    rig.run(1);
    let file = rig.last(Part::File);
    assert_eq!(rig.drain(), [Action::Save(file, seconds(5))]);
}

#[test]
fn graphics_card_that_keeps_failing_does_not_make_file_after_file() {
    let mut rig = Rig::recording();
    rig.run(2);
    for _ in 0..3 {
        rig.lose(Part::Encoder, BROKEN);
        rig.make_ready();
        rig.run(10);
        assert_eq!(rig.director.state(), State::Recording);
    }
    rig.lose(Part::Encoder, BROKEN);
    rig.make_ready();
    rig.run(9);
    rig.lose(Part::Encoder, BROKEN);
    assert_eq!(rig.director.state(), State::Finishing);
    assert_eq!(
        rig.opened.iter().filter(|it| it.part == Part::File).count(),
        5
    );
}

#[test]
fn saved_file_counts_when_the_next_one_does_not_start() {
    let mut rig = Rig::recording();
    rig.run(2);
    let first = rig.last(Part::File);
    let mixer = rig.last(Part::Mixer);
    rig.lose(Part::Encoder, BROKEN);
    rig.tell(Event::Drained(mixer));
    rig.tell(Event::Saved(first));
    let second = rig.last(Part::File);
    let reason = Reason::Late(Part::Picture);
    assert!(rig.wait(15_000).ends_with(&[
        Action::Discard(second),
        Action::Quit(Outcome::Saved(reason))
    ]));
}

#[test]
fn file_without_a_picture_counts_only_when_there_is_no_other() {
    let nothing = Reason::Lost(Part::Picture, Failure::Silent);
    for (command, reason) in [
        (Command::Stop, nothing),
        (Command::DiskFull, Reason::DiskFull),
    ] {
        let mut rig = Rig::recording();
        rig.wait(50);
        rig.order(command);
        rig.drain();
        assert_eq!(
            rig.lose(Part::File, Failure::Silent),
            [Action::Quit(Outcome::Failed(reason))]
        );
    }

    for is_first_empty in [false, true] {
        let mut rig = Rig::recording();
        rig.run(1);
        let (first, mixer) = (rig.last(Part::File), rig.last(Part::Mixer));
        rig.lose(Part::Encoder, BROKEN);
        rig.tell(Event::Drained(mixer));
        rig.make_ready();
        rig.run(1);
        rig.order(Command::Stop);
        rig.drain();
        let second = rig.last(Part::File);
        let (empty, saved) = if is_first_empty {
            (first, second)
        } else {
            (second, first)
        };
        assert_eq!(rig.tell(Event::Lost(empty, Failure::Silent)), []);
        assert_eq!(
            rig.tell(Event::Saved(saved)),
            [Action::Quit(Outcome::Saved(Reason::Asked))]
        );
    }
}

#[test]
fn stuck_encoder_does_not_hold_the_file_back() {
    let mut rig = Rig::recording();
    rig.run(2);
    let encoder = rig.last(Part::Encoder);
    assert_eq!(rig.tell(Event::Drained(encoder)), []);
    rig.order(Command::Stop);
    let file = rig.last(Part::File);
    rig.tell(Event::Drained(rig.last(Part::Mixer)));
    assert_eq!(rig.wait(4_950), []);
    assert_eq!(rig.wait(50), [Action::Save(file, seconds(2))]);

    let mut rig = Rig::recording();
    rig.run(2);
    rig.order(Command::Stop);
    rig.tell(Event::Drained(rig.last(Part::Mixer)));
    let file = rig.last(Part::File);
    assert_eq!(
        rig.lose(Part::Encoder, BROKEN),
        [Action::Save(file, seconds(2))]
    );
}

#[test]
fn saving_may_take_long_but_must_move_on() {
    let mut rig = Rig::recording();
    rig.run(2);
    rig.order(Command::Stop);
    rig.drain();
    let file = rig.last(Part::File);
    for progress in [Event::Written(file, Track::Video), Event::Saving(file)] {
        for _ in 0..12 {
            assert_eq!(rig.wait(49_950), []);
            assert_eq!(rig.tell(progress), []);
        }
    }
    assert_eq!(
        rig.wait(50_000),
        [Action::Quit(Outcome::Failed(Reason::Late(Part::File)))]
    );
}

#[test]
fn picture_track_that_stands_still_ends_the_recording() {
    let mut rig = Rig::recording();
    rig.run(2);
    let file = rig.last(Part::File);
    assert_eq!(rig.wait(4_950), []);
    assert_eq!(rig.tell(Event::Written(file, Track::Audio)), []);
    assert_eq!(rig.wait(50), [Action::End(rig.now)]);
    let reason = Reason::Late(Part::File);
    assert_eq!(rig.finish(), [Action::Quit(Outcome::Saved(reason))]);
}

#[test]
fn unwritable_file_ends_the_recording_and_the_draft_stays() {
    let mut rig = Rig::recording();
    rig.run(2);
    let failed = Action::Quit(Outcome::Failed(Reason::Lost(Part::File, BROKEN)));
    assert_eq!(rig.lose(Part::File, BROKEN), [Action::End(rig.now), failed]);

    for is_saving in [false, true] {
        let mut rig = Rig::recording();
        rig.run(2);
        rig.order(Command::Stop);
        if is_saving {
            rig.drain();
        }
        assert_eq!(rig.lose(Part::File, BROKEN), [failed]);
    }
}

#[test]
fn broken_mixer_ends_the_recording_and_saves_it() {
    let mut rig = Rig::recording();
    rig.run(2);
    assert_eq!(rig.lose(Part::Mixer, BROKEN), [Action::End(rig.now)]);
    let file = rig.last(Part::File);
    assert_eq!(
        rig.tell(Event::Drained(rig.last(Part::Encoder))),
        [Action::Save(file, seconds(2))]
    );
}

#[test]
fn sound_alone_needs_neither_picture_nor_encoder() {
    let mut rig = Rig::new(Request {
        has_picture: false,
        ..request(&[Source::Microphone])
    });
    assert_eq!(
        parts_opened(&rig.actions),
        [Part::Mixer, Part::File, Part::Source(Source::Microphone)]
    );
    rig.make_ready();
    rig.run(10);
    rig.order(Command::Toggle);
    let file = rig.last(Part::File);
    assert_eq!(
        rig.tell(Event::Drained(rig.last(Part::Mixer))),
        [Action::Save(file, seconds(10))]
    );
}

struct Dice(u64);

impl Dice {
    fn throw(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % sides
    }

    fn pick<T: Copy>(&mut self, choices: &[T]) -> T {
        choices[self.throw(choices.len())]
    }

    fn input(&mut self, rig: &Rig) -> Input {
        let source = self.pick(&[Source::Computer, Source::Microphone, Source::Camera]);
        let command = self.pick(&[
            Command::Toggle,
            Command::Skip,
            Command::Pause,
            Command::Pause,
            Command::Delete,
            Command::Restart,
            Command::Lock,
            Command::Sleep,
            Command::DiskFull,
            Command::TurnOn(source),
            Command::TurnOff(source),
        ]);
        let recent = rig.opened.len().saturating_sub(6);
        let opening = self.pick(&rig.opened[recent..]);
        let failure = self.pick(&[Failure::Gone, Failure::Forbidden, Failure::Silent, BROKEN]);
        let track = self.pick(&[Track::Video, Track::Audio]);
        let event = self.pick(&[
            Event::Lost(opening, failure),
            Event::Written(opening, track),
            Event::Drained(opening),
            Event::Saving(opening),
            Event::Saved(opening),
            Event::DevicesChanged,
        ]);
        match self.throw(40) {
            0 => {
                let early = self.throw(3) as i64 * SECOND;
                Input::Command(command, Moment(rig.now.0 - early))
            }
            1..=8 if event == Event::Saved(opening) && rig.is_lost(opening) => Input::Tick,
            1..=8 => Input::Event(event),
            9..=32 => Input::Event(Event::Ready(opening)),
            _ => Input::Tick,
        }
    }
}

#[test]
fn no_order_of_events_loses_a_file_or_hangs() {
    for seed in 0..3_000 {
        let mut dice = Dice(seed);
        let mut rig = Rig::new(Request {
            countdown: dice.pick(&[0, SECOND]),
            limit: dice.pick(&[None, Some(seconds(30))]),
            ..request(&[Source::Computer])
        });
        if dice.throw(4) > 0 {
            rig.wait(1_000);
            rig.make_ready();
        }
        for _ in 0..200 {
            rig.now.0 += dice.pick(&[0, SECOND / 20, SECOND, 4 * SECOND]);
            let input = dice.input(&rig);
            rig.give(input);
        }
        rig.order(Command::Stop);
        if dice.throw(2) > 0 {
            save_everything(&mut rig);
        }
        rig.wait(60_000);
        assert!(matches!(rig.director.state(), State::Done | State::Failed));
        check_actions(&rig);
        check_openings(&rig);
        check_files(&rig.steps);
        for source in [Source::Computer, Source::Microphone, Source::Camera] {
            check_source(&rig.steps, Part::Source(source));
        }
    }
}

fn check_actions(rig: &Rig) {
    let count = |wanted: fn(&Action) -> bool| {
        let actions = rig.actions.iter();
        actions.filter(|action| wanted(action)).count()
    };
    assert_eq!(count(|action| matches!(action, Action::Quit(_))), 1);
    assert!(matches!(rig.actions.last(), Some(Action::Quit(_))));
    assert_eq!(
        count(|action| matches!(action, Action::Begin(_))),
        count(|action| matches!(action, Action::End(_)))
    );
    let mut is_running = false;
    for action in &rig.actions {
        match action {
            Action::Begin(_) | Action::Resume(_) => {
                assert!(!is_running);
                is_running = true;
            }
            Action::Pause(_) => {
                assert!(is_running);
                is_running = false;
            }
            Action::End(_) => is_running = false,
            Action::Save(_, end) => assert!(end.0 > 0),
            _ => {}
        }
    }
}

fn save_everything(rig: &mut Rig) {
    for opening in rig.opened.clone() {
        rig.tell(Event::Drained(opening));
    }
    for opening in rig.opened.clone() {
        if !rig.is_lost(opening) {
            rig.tell(Event::Saved(opening));
        }
    }
}

fn check_openings(rig: &Rig) {
    for opening in &rig.opened {
        let ends = rig.actions.iter().filter(|action| match action {
            Action::Close(ended) | Action::Save(ended, _) | Action::Discard(ended) => {
                ended == opening
            }
            _ => false,
        });
        let is_lost_file = opening.part == Part::File && rig.is_lost(*opening);
        assert!(ends.count() == 1 || is_lost_file);
    }
}

fn check_source(steps: &[Step], part: Part) {
    let mut current = None;
    let mut opened = 0;
    let (mut is_ready, mut is_lost, mut is_told) = (false, false, false);
    for step in steps {
        match step.input {
            Input::Event(Event::Ready(opening)) if Some(opening) == current => {
                is_ready = !is_lost;
            }
            Input::Event(Event::Lost(opening, _)) if Some(opening) == current => is_lost = true,
            Input::Command(Command::TurnOn(source), _) if Part::Source(source) == part => {
                is_told = false;
            }
            _ => {}
        }
        for action in &step.actions {
            match *action {
                Action::Open(opening) if opening.part == part => {
                    current = Some(opening);
                    opened = step.awake;
                    (is_ready, is_lost) = (false, false);
                }
                Action::Close(opening) if Some(opening) == current => current = None,
                Action::Warn(Warning::SourceLost(source, failure))
                    if Part::Source(source) == part =>
                {
                    assert!(!is_told || failure == Failure::Forbidden);
                    is_told = true;
                }
                Action::Restored(opening) if opening.part == part => is_told = false,
                _ => {}
            }
        }
        if !step.is_active || current.is_none() {
            continue;
        }
        if is_lost || (!is_ready && step.awake - opened >= 5 * SECOND) {
            assert!(is_told);
        } else if is_ready {
            assert!(!is_told);
        }
    }
}

struct Kept {
    file: Opening,
    end: MediaTime,
    is_given_to_save: bool,
    is_lost: bool,
    is_empty: bool,
    is_saved: bool,
    is_told: bool,
}

fn check_files(steps: &[Step]) {
    let mut files: Vec<Kept> = Vec::new();
    let mut current = None;
    let mut first = 0;
    let mut line = Timeline::start(Moment(0));
    for step in steps {
        if let Input::Event(Event::Saved(saved)) = step.input {
            for kept in files.iter_mut().filter(|kept| kept.file == saved) {
                kept.is_saved |= kept.is_given_to_save && !kept.is_lost;
            }
        }
        let emptied = match step.input {
            Input::Event(Event::Lost(file, Failure::Silent)) => Some(file),
            _ => None,
        };
        for kept in files.iter_mut().filter(|kept| Some(kept.file) == emptied) {
            kept.is_empty |= !kept.is_lost && !kept.is_saved && !kept.is_told;
        }
        for action in &step.actions {
            match *action {
                Action::Open(opening) if opening.part == Part::File => current = Some(opening),
                Action::Begin(at) => line = Timeline::start(at),
                Action::Pause(at) => line.pause(at),
                Action::Resume(at) => line.resume(at),
                Action::End(at) => {
                    line.stop(at);
                    files.push(Kept {
                        file: current.unwrap(),
                        end: line.elapsed(at),
                        is_given_to_save: false,
                        is_lost: false,
                        is_empty: current == emptied,
                        is_saved: false,
                        is_told: false,
                    });
                }
                Action::Discard(file) => {
                    let is_wanted = matches!(
                        step.input,
                        Input::Command(Command::Delete | Command::Restart, _)
                    );
                    if let Some(kept) = files.pop_if(|kept| kept.file == file) {
                        assert!(is_wanted || kept.end == MediaTime(0));
                    }
                    if is_wanted {
                        first = files.len();
                    }
                }
                Action::Quit(outcome) => check_outcome(outcome, &files, first),
                Action::Save(changed, _)
                | Action::Restored(changed)
                | Action::Warn(Warning::FileLost(changed, _)) => {
                    for kept in files.iter_mut().filter(|kept| kept.file == changed) {
                        kept.is_told = matches!(action, Action::Warn(_));
                        if let Action::Save(_, end) = action {
                            assert_eq!(kept.end, *end);
                            kept.is_given_to_save = true;
                        }
                    }
                }
                _ => {}
            }
        }
        if let Input::Event(Event::Lost(lost, _)) = step.input {
            for kept in files.iter_mut().filter(|kept| kept.file == lost) {
                kept.is_lost |= !kept.is_saved;
            }
        }
    }
}

fn check_outcome(outcome: Outcome, files: &[Kept], first: usize) {
    let ended = &files[first..];
    let last = ended.iter().rfind(|kept| !kept.is_empty);
    match outcome {
        Outcome::Saved(_) => assert!(last.unwrap().is_saved),
        Outcome::Dropped => assert!(ended.is_empty()),
        Outcome::Failed(_) => assert!(last.is_none_or(|kept| !kept.is_saved)),
    }
    for (index, kept) in files.iter().enumerate() {
        let is_outcome = index >= first && index + 1 == files.len();
        let is_unsaved_outcome = is_outcome && !kept.is_saved;
        assert!(kept.is_saved != kept.is_told || is_unsaved_outcome || kept.is_empty);
    }
}

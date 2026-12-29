mod endings;
#[cfg(test)]
mod tests;

use std::mem;
use std::time::Duration;

use crate::recording::director::endings::Ending;
use crate::recording::packet::Track;
use crate::recording::timeline::{MediaTime, Moment, SECOND, Timeline};
use crate::settings::video::Video;

pub const TICK: Duration = Duration::from_millis(50);

const LONGEST_STEP: i64 = 2 * SECOND;
const START_PATIENCE: i64 = 15 * SECOND;
const OPENING_PATIENCE: i64 = 5 * SECOND;
const SOUND_PATIENCE: i64 = SECOND / 2;
const SOURCE_RETRIES: [i64; 4] = [3 * SECOND, 10 * SECOND, 30 * SECOND, 60 * SECOND];
const GRAPHICS_RETRY: i64 = SECOND / 2;
const STEADY_AFTER: i64 = SECOND;
const PICTURE_PATIENCE: i64 = 5 * SECOND;
const WRITING_PATIENCE: i64 = 5 * SECOND;
const SHORTEST_NEXT_FILE: i64 = 10 * SECOND;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Preparing,
    Counting { zero: Moment },
    Recording,
    Paused,
    Finishing,
    Done,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Computer,
    Microphone,
    Camera,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Picture,
    Encoder,
    Mixer,
    File,
    Source(Source),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opening {
    pub part: Part,
    pub number: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Gone,
    Forbidden,
    Busy,
    Silent,
    Broken(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Toggle,
    Skip,
    Pause,
    Delete,
    Restart,
    Stop,
    Lock,
    Sleep,
    WindowClosed,
    DiskFull,
    TurnOn(Source),
    TurnOff(Source),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Ready(Opening),
    Lost(Opening, Failure),
    Written(Opening, Track),
    Drained(Opening),
    Saving(Opening),
    Saved(Opening),
    DevicesChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Command(Command, Moment),
    Event(Event),
    Tick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Asked,
    TimeOver,
    WindowClosed,
    DiskFull,
    Slept,
    Late(Part),
    Lost(Part, Failure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    SourceLost(Source, Failure),
    NextFile(Failure),
    FileLost(Opening, Reason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved(Reason),
    Dropped,
    Failed(Reason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open(Opening),
    Close(Opening),
    Begin(Moment),
    Pause(Moment),
    Resume(Moment),
    End(Moment),
    Save(Opening, MediaTime),
    Discard(Opening),
    Warn(Warning),
    Restored(Opening),
    Quit(Outcome),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub has_picture: bool,
    pub sources: Vec<Source>,
    pub countdown: i64,
    pub limit: Option<MediaTime>,
}

impl Request {
    pub fn new(video: &Video, has_picture: bool) -> Self {
        let sources = [
            (Source::Computer, video.computer.is_on),
            (Source::Microphone, video.microphone.is_on),
            (Source::Camera, video.camera.is_on && has_picture),
        ];
        Self {
            has_picture,
            sources: sources
                .into_iter()
                .filter_map(|(source, is_on)| is_on.then_some(source))
                .collect(),
            countdown: i64::from(video.countdown.seconds()) * SECOND,
            limit: video
                .automatic_stop
                .minutes()
                .map(|minutes| MediaTime(i64::from(minutes) * 60 * SECOND)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Condition {
    Opening,
    Late,
    Ready,
    Lost,
}

#[derive(Debug)]
struct Member {
    opening: Opening,
    condition: Condition,
    since: i64,
    failures: usize,
    retry: Option<i64>,
    reported: Option<Failure>,
}

impl Member {
    fn is_required(&self) -> bool {
        !matches!(self.opening.part, Part::Source(_))
    }

    fn delays_start(&self, awake: i64) -> bool {
        self.opening.part != Part::Source(Source::Camera)
            && self.condition == Condition::Opening
            && self.reported.is_none()
            && awake - self.since < SOUND_PATIENCE
    }

    fn is_steady(&self, awake: i64) -> bool {
        self.condition == Condition::Ready && awake - self.since >= STEADY_AFTER
    }

    fn is_due(&self, awake: i64) -> bool {
        self.retry.is_some_and(|retry| retry <= awake)
    }

    fn next_retry(&mut self, awake: i64) -> i64 {
        if let Some(retry) = self.retry {
            return retry;
        }
        let step = self.failures.min(SOURCE_RETRIES.len() - 1);
        self.failures += 1;
        awake + SOURCE_RETRIES[step]
    }

    fn lose(&mut self, failure: Failure, retry: Option<i64>) {
        self.condition = Condition::Lost;
        self.retry = retry;
        self.reported = Some(failure);
    }

    fn fault(&self) -> Reason {
        let part = self.opening.part;
        self.reported
            .map_or(Reason::Late(part), |failure| Reason::Lost(part, failure))
    }
}

#[derive(Debug)]
pub struct Director {
    request: Request,
    state: State,
    members: Vec<Member>,
    openings: u32,
    timeline: Option<Timeline>,
    recorded: i64,
    latest: Moment,
    awake: i64,
    prepared: i64,
    written: i64,
    shown: i64,
    endings: Vec<Ending>,
    set_aside: usize,
    reason: Reason,
    actions: Vec<Action>,
}

impl Director {
    pub fn start(request: Request, now: Moment) -> (Self, Vec<Action>) {
        let sources = request.sources.clone();
        let mut director = Self {
            request,
            state: State::Preparing,
            members: Vec::new(),
            openings: 0,
            timeline: None,
            recorded: 0,
            latest: now,
            awake: 0,
            prepared: 0,
            written: 0,
            shown: 0,
            endings: Vec::new(),
            set_aside: 0,
            reason: Reason::Asked,
            actions: Vec::new(),
        };
        if director.request.has_picture {
            director.open(Part::Picture);
        }
        director.prepare_file();
        for source in sources {
            director.open(Part::Source(source));
        }
        director.count_down();
        let actions = mem::take(&mut director.actions);
        (director, actions)
    }

    pub const fn state(&self) -> State {
        self.state
    }

    pub fn handle(&mut self, input: Input, now: Moment) -> Vec<Action> {
        let now = now.max(self.latest);
        self.awake += (now.0 - self.latest.0).min(LONGEST_STEP);
        self.latest = now;
        let at = match input {
            Input::Command(_, at) => at.min(now),
            Input::Event(_) | Input::Tick => now,
        };
        self.stop_at_limit(at);
        match input {
            Input::Command(command, _) if self.is_active() => self.obey(command, at),
            Input::Event(event) if !self.is_over() => self.notice(event),
            _ => {}
        }
        self.advance();
        mem::take(&mut self.actions)
    }

    pub const fn has_begun(&self) -> bool {
        self.timeline.is_some() || self.is_next_file()
    }

    const fn is_active(&self) -> bool {
        matches!(
            self.state,
            State::Preparing | State::Counting { .. } | State::Recording | State::Paused
        )
    }

    const fn is_over(&self) -> bool {
        matches!(self.state, State::Done | State::Failed)
    }

    const fn is_next_file(&self) -> bool {
        self.endings.len() > self.set_aside
    }

    fn obey(&mut self, command: Command, at: Moment) {
        match command {
            Command::Toggle | Command::Stop => self.stop(at, Reason::Asked),
            Command::Skip => self.skip_countdown(),
            Command::Pause if self.state == State::Paused => self.resume(at),
            Command::Pause | Command::Lock => self.pause(at),
            Command::Delete => self.delete(at),
            Command::Restart => self.restart(at),
            Command::Sleep => self.stop(at, Reason::Slept),
            Command::WindowClosed => self.stop(at, Reason::WindowClosed),
            Command::DiskFull => self.stop(at, Reason::DiskFull),
            Command::TurnOn(source) => self.turn_on(source),
            Command::TurnOff(source) => self.turn_off(source),
        }
    }

    fn notice(&mut self, event: Event) {
        match event {
            Event::Ready(opening) if self.is_active() => self.welcome(opening),
            Event::Ready(_) => {}
            Event::Lost(opening, failure) => self.lose(opening, failure),
            Event::Written(file, track) => {
                self.note_written(file, track);
                self.note_saving(file);
            }
            Event::Drained(opening) => self.note_drained(opening),
            Event::Saving(file) => self.note_saving(file),
            Event::Saved(file) => self.note_saved(file),
            Event::DevicesChanged => self.retry_sources_now(),
        }
    }

    fn advance(&mut self) {
        if self.is_active() {
            self.give_up_late_sources();
            self.reopen_lost();
        }
        if let State::Counting { zero } = self.state
            && self.latest >= zero
        {
            self.state = State::Preparing;
        }
        match self.state {
            State::Preparing => self.begin_when_ready(),
            State::Recording => self.watch_recording(),
            _ => {}
        }
        self.bring_files_to_an_end();
        if self.state == State::Finishing {
            self.finish();
        }
    }

    fn open(&mut self, part: Part) {
        let replaced = self.close(part);
        let failures = replaced.as_ref().map_or(0, |member| member.failures);
        let reported = replaced.and_then(|member| member.reported);
        self.openings += 1;
        let opening = Opening {
            part,
            number: self.openings,
        };
        self.actions.push(Action::Open(opening));
        self.members.push(Member {
            opening,
            condition: Condition::Opening,
            since: self.awake,
            failures,
            retry: None,
            reported,
        });
    }

    fn close(&mut self, part: Part) -> Option<Member> {
        let member = self.take_member(part)?;
        self.actions.push(Action::Close(member.opening));
        Some(member)
    }

    fn prepare_file(&mut self) {
        if self.request.has_picture {
            self.open(Part::Encoder);
        }
        self.open(Part::Mixer);
        self.open(Part::File);
        self.prepared = self.awake;
    }

    const fn count_down(&mut self) {
        self.state = if self.request.countdown > 0 {
            State::Counting {
                zero: Moment(self.latest.0 + self.request.countdown),
            }
        } else {
            State::Preparing
        };
    }

    const fn skip_countdown(&mut self) {
        if matches!(self.state, State::Counting { .. }) {
            self.state = State::Preparing;
        }
    }

    fn begin_when_ready(&mut self) {
        let mut required = self.members.iter().filter(|member| member.is_required());
        if let Some(missing) = required.find(|member| member.condition != Condition::Ready) {
            if self.awake - self.prepared >= START_PATIENCE {
                self.stop(self.latest, missing.fault());
            }
            return;
        }
        let mut sources = self.members.iter().filter(|member| !member.is_required());
        if !sources.any(|source| source.delays_start(self.awake)) {
            self.begin();
        }
    }

    fn begin(&mut self) {
        self.timeline = Some(Timeline::start(self.latest));
        self.actions.push(Action::Begin(self.latest));
        self.watch_from_now();
    }

    const fn watch_from_now(&mut self) {
        self.state = State::Recording;
        self.written = self.awake;
        self.shown = self.awake;
    }

    fn pause(&mut self, at: Moment) {
        if self.state == State::Paused {
            return;
        }
        if let Some(timeline) = &mut self.timeline {
            timeline.pause(at);
            self.actions.push(Action::Pause(at));
        }
        self.state = State::Paused;
    }

    fn resume(&mut self, at: Moment) {
        if let Some(timeline) = &mut self.timeline {
            timeline.resume(at);
            self.actions.push(Action::Resume(at));
            self.watch_from_now();
            return;
        }
        self.prepared = self.awake;
        if self.is_next_file() {
            self.state = State::Preparing;
        } else {
            self.count_down();
        }
    }

    fn stop_at_limit(&mut self, at: Moment) {
        let (State::Recording, Some(limit), Some(timeline)) =
            (self.state, self.request.limit, &self.timeline)
        else {
            return;
        };
        let rest = MediaTime((limit.0 - self.recorded).max(0));
        if timeline.elapsed(at) >= rest {
            let end = timeline.moment_of(rest).unwrap_or(at);
            self.stop(end, Reason::TimeOver);
        }
    }

    fn stop(&mut self, at: Moment, reason: Reason) {
        self.end_file(at);
        self.reason = reason;
        self.state = State::Finishing;
    }

    fn delete(&mut self, at: Moment) {
        self.drop_recording(at);
        self.reason = Reason::Asked;
        self.state = State::Finishing;
    }

    fn restart(&mut self, at: Moment) {
        self.drop_recording(at);
        self.prepare_file();
        self.count_down();
    }

    fn drop_recording(&mut self, at: Moment) {
        self.end_timeline(at);
        self.discard_file();
        self.recorded = 0;
        self.set_aside = self.endings.len();
    }

    fn end_timeline(&mut self, at: Moment) -> MediaTime {
        let Some(mut timeline) = self.timeline.take() else {
            return MediaTime(0);
        };
        timeline.stop(at);
        self.actions.push(Action::End(at));
        timeline.elapsed(at)
    }

    fn discard_file(&mut self) {
        if let Some(file) = self.take_member(Part::File) {
            self.actions.push(Action::Discard(file.opening));
        }
    }

    fn go_on_in_next_file(&mut self, failure: Failure) {
        self.end_file(self.latest);
        if self.is_next_file() {
            self.actions.push(Action::Warn(Warning::NextFile(failure)));
        }
        self.open(Part::Picture);
        self.prepare_file();
        if self.state != State::Paused {
            self.state = State::Preparing;
        }
    }

    fn welcome(&mut self, opening: Opening) {
        let awake = self.awake;
        let Some(member) = self.current(opening) else {
            return;
        };
        if !matches!(member.condition, Condition::Opening | Condition::Late) {
            return;
        }
        member.condition = Condition::Ready;
        member.since = awake;
        member.failures = 0;
        member.retry = None;
        let was_reported = member.reported.take().is_some();
        if was_reported && matches!(opening.part, Part::Source(_)) {
            self.actions.push(Action::Restored(opening));
        }
    }

    fn lose(&mut self, opening: Opening, failure: Failure) {
        let is_active = self.is_active();
        let is_working = self
            .current(opening)
            .is_some_and(|member| member.condition != Condition::Lost);
        if !is_active || !is_working {
            self.lose_while_ending(opening, failure);
            return;
        }
        match opening.part {
            Part::Source(source) => self.lose_source(source, Condition::Lost, failure),
            Part::Picture => self.lose_graphics(Part::Picture, failure),
            Part::Encoder if self.timeline.is_some() => self.lose_working_encoder(failure),
            Part::Encoder => self.lose_graphics(Part::Encoder, failure),
            Part::Mixer => self.lose_mixer(failure),
            Part::File => {
                self.stop(self.latest, Reason::Lost(Part::File, failure));
                self.lose_while_ending(opening, failure);
            }
        }
    }

    fn lose_source(&mut self, source: Source, condition: Condition, failure: Failure) {
        let is_retried = source != Source::Camera && failure != Failure::Forbidden;
        let awake = self.awake;
        let Some(member) = self.member_mut(Part::Source(source)) else {
            return;
        };
        member.condition = condition;
        member.retry = is_retried.then(|| member.next_retry(awake));
        let is_news = member
            .reported
            .is_none_or(|known| known != failure && failure == Failure::Forbidden);
        if is_news {
            member.reported = Some(failure);
            self.actions
                .push(Action::Warn(Warning::SourceLost(source, failure)));
        }
    }

    fn lose_graphics(&mut self, part: Part, failure: Failure) {
        let awake = self.awake;
        let has_begun = self.has_begun();
        let Some(member) = self.member_mut(part) else {
            return;
        };
        let was_ready = member.condition == Condition::Ready;
        let was_ever_ready = was_ready || member.reported.is_some();
        let pause = if member.is_steady(awake) {
            0
        } else {
            GRAPHICS_RETRY
        };
        member.lose(failure, Some(awake + pause));
        if !has_begun && !was_ever_ready {
            self.stop(self.latest, Reason::Lost(part, failure));
        }
    }

    fn lose_working_encoder(&mut self, failure: Failure) {
        if let Some(encoder) = self.member_mut(Part::Encoder) {
            encoder.lose(failure, None);
        }
        if self.is_next_file_worth_it() {
            self.go_on_in_next_file(failure);
        } else {
            self.stop(self.latest, Reason::Lost(Part::Encoder, failure));
        }
    }

    fn lose_mixer(&mut self, failure: Failure) {
        if let Some(mixer) = self.member_mut(Part::Mixer) {
            mixer.lose(failure, None);
        }
        self.stop(self.latest, Reason::Lost(Part::Mixer, failure));
    }

    fn is_next_file_worth_it(&self) -> bool {
        let is_long_enough = self
            .timeline
            .as_ref()
            .is_some_and(|timeline| timeline.elapsed(self.latest).0 >= SHORTEST_NEXT_FILE);
        !self.is_next_file() || is_long_enough
    }

    fn turn_on(&mut self, source: Source) {
        self.turn_off(source);
        self.open(Part::Source(source));
    }

    fn turn_off(&mut self, source: Source) {
        self.close(Part::Source(source));
    }

    fn retry_sources_now(&mut self) {
        let awake = self.awake;
        for member in &mut self.members {
            if member.is_required() {
                continue;
            }
            member.failures = 0;
            member.retry = member.retry.map(|_| awake);
        }
    }

    fn give_up_late_sources(&mut self) {
        let late: Vec<Source> = self
            .members
            .iter()
            .filter(|member| {
                member.condition == Condition::Opening
                    && self.awake - member.since >= OPENING_PATIENCE
            })
            .filter_map(|member| match member.opening.part {
                Part::Source(source) => Some(source),
                _ => None,
            })
            .collect();
        for source in late {
            self.lose_source(source, Condition::Late, Failure::Silent);
        }
    }

    fn reopen_lost(&mut self) {
        let due: Vec<Part> = self
            .members
            .iter()
            .filter(|member| member.is_due(self.awake))
            .map(|member| member.opening.part)
            .collect();
        for part in due {
            self.open(part);
        }
    }

    fn watch_recording(&mut self) {
        let picture = self
            .members
            .iter()
            .find(|member| member.opening.part == Part::Picture);
        if picture.is_none_or(|picture| picture.is_steady(self.awake)) {
            self.shown = self.awake;
        }
        let missing = picture
            .filter(|picture| picture.condition != Condition::Ready)
            .map(Member::fault);
        let reason = match missing {
            Some(fault) if self.awake - self.shown >= PICTURE_PATIENCE => fault,
            _ if self.awake - self.written >= WRITING_PATIENCE => Reason::Late(Part::File),
            _ => return,
        };
        self.stop(self.latest, reason);
    }

    fn note_written(&mut self, file: Opening, track: Track) {
        let leading = if self.request.has_picture {
            Track::Video
        } else {
            Track::Audio
        };
        if track == leading && self.current(file).is_some() {
            self.written = self.awake;
        }
    }

    fn take_member(&mut self, part: Part) -> Option<Member> {
        let index = self
            .members
            .iter()
            .position(|member| member.opening.part == part)?;
        Some(self.members.remove(index))
    }

    fn member_mut(&mut self, part: Part) -> Option<&mut Member> {
        self.members
            .iter_mut()
            .find(|member| member.opening.part == part)
    }

    fn current(&mut self, opening: Opening) -> Option<&mut Member> {
        self.members
            .iter_mut()
            .find(|member| member.opening == opening)
    }
}

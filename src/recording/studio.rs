#[cfg(test)]
mod tests;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::pages;
use crate::recording::awake::SleepWatch;
use crate::recording::capture::Target;
use crate::recording::director::{Command, State, TICK};
use crate::recording::guard::Guard;
use crate::recording::hardware::Equipment;
use crate::recording::inbox::{Message, Reporter};
use crate::recording::messages::{self, Ending, News};
use crate::recording::panel::{self, Choice, Remote, Stage, Status, Warning};
use crate::recording::space::Space;
use crate::recording::take::{Details, Take};
use crate::recording::timeline::{MILLISECOND, MediaTime, Moment, SECOND};
use crate::settings::Settings;
use crate::settings::video::Video;

const TICK_TIME: i64 = TICK.as_millis() as i64 * MILLISECOND;
const NANOSECONDS_PER_UNIT: u64 = 1_000_000_000 / SECOND as u64;
const SPACE_LEFT_FREE: u64 = 500_000_000;

pub struct Place {
    pub settings: PathBuf,
    pub drafts: PathBuf,
    pub file_name: String,
}

pub struct Lines {
    pub sender: Sender<Message>,
    pub messages: Receiver<Message>,
    pub panel: Remote,
    pub agent: Sender<News>,
}

pub struct Studio<Open> {
    place: Place,
    open: Open,
    lines: Lines,
    guard: Arc<Guard>,
    take: Option<Take>,
    runs: u32,
    next_tick: Moment,
    sleep: SleepWatch,
    room: u64,
    has_lost_choice: bool,
    shown: Option<Status>,
    told: News,
    panel_fault: Option<String>,
    last_news: Option<News>,
    threads: Vec<JoinHandle<()>>,
}

impl<E: Equipment, Open: FnMut(Target, &Video) -> E> Studio<Open> {
    pub fn new(place: Place, open: Open, lines: Lines, guard: Arc<Guard>) -> Self {
        let now = Moment::now();
        Self {
            place,
            open,
            lines,
            guard,
            take: None,
            runs: 0,
            next_tick: now,
            sleep: SleepWatch::start(now),
            room: u64::MAX,
            has_lost_choice: false,
            shown: None,
            told: News::Waiting,
            panel_fault: None,
            last_news: None,
            threads: Vec::new(),
        }
    }

    pub fn run(mut self) -> (News, Vec<JoinHandle<()>>) {
        loop {
            if self.state() != Some(State::Finishing) {
                self.guard.rest();
            }
            let message = self.next_message();
            self.guard.expect_progress();
            if let Err(error) = self.advance(message) {
                self.last_news = Some(News::Failed {
                    reason: error.to_string(),
                    kept: self.take.as_ref().and_then(Take::kept),
                });
            }
            self.settle();
            if let Some(news) = self.last_news.take() {
                self.lines.panel.close();
                return (news, self.threads);
            }
            self.show();
        }
    }

    fn next_message(&self) -> Option<Message> {
        if self.take.is_none() {
            return self.lines.messages.recv().ok();
        }
        let rest = (self.next_tick.0 - Moment::now().0).max(0) as u64;
        let rest = Duration::from_nanos(rest * NANOSECONDS_PER_UNIT);
        self.lines.messages.recv_timeout(rest).ok()
    }

    fn state(&self) -> Option<State> {
        self.take.as_ref().map(Take::state)
    }

    fn advance(&mut self, message: Option<Message>) -> io::Result<()> {
        let now = Moment::now();
        if let Some(start) = self.sleep.start_of_sleep(now) {
            self.command(Command::Sleep, start)?;
        }
        if let Some(message) = message {
            self.handle(message)?;
        }
        let Some(take) = self.take.as_mut().filter(|_| now >= self.next_tick) else {
            return Ok(());
        };
        self.next_tick = Moment(now.0 + TICK_TIME);
        take.tick(now)
    }

    fn handle(&mut self, message: Message) -> io::Result<()> {
        match message {
            Message::Panel(order, at) => self.obey_panel(order, at),
            Message::PanelGone(fault) => self.lose_panel(fault),
            Message::Agent(order) => self.obey_agent(order),
            Message::System(command, at) => self.command(command, at),
            Message::Offers(offered) => {
                self.lines.panel.offer(offered);
                Ok(())
            }
            Message::Space(space) => self.check_space(space),
            Message::Part(run, report) => {
                let take = self.take.as_mut().filter(|take| take.run() == run);
                take.map_or(Ok(()), |take| take.notice(report))
            }
        }
    }

    fn command(&mut self, command: Command, at: Moment) -> io::Result<()> {
        let take = self.take.as_mut();
        take.map_or(Ok(()), |take| take.command(command, at))
    }

    fn obey_panel(&mut self, order: panel::Order, at: Moment) -> io::Result<()> {
        let is_paused = self.state() == Some(State::Paused);
        let command = match order {
            panel::Order::Change(choice) => {
                self.store(choice);
                return Ok(());
            }
            panel::Order::Start { target, video } => return self.start(target, *video),
            panel::Order::Close => {
                self.last_news = Some(News::Cancelled);
                return Ok(());
            }
            panel::Order::CancelCountdown => {
                if let Some(take) = &mut self.take {
                    take.is_cancelled = true;
                }
                Command::Delete
            }
            panel::Order::Pause if is_paused => return Ok(()),
            panel::Order::Resume if !is_paused => return Ok(()),
            panel::Order::Pause | panel::Order::Resume => Command::Pause,
            panel::Order::SkipCountdown => Command::Skip,
            panel::Order::StartAgain => Command::Restart,
            panel::Order::Delete => Command::Delete,
            panel::Order::Stop => Command::Stop,
        };
        self.command(command, at)
    }

    fn obey_agent(&mut self, order: messages::Order) -> io::Result<()> {
        match order {
            messages::Order::Toggle(_) if self.take.is_none() => self.lines.panel.start(),
            messages::Order::Toggle(at) => return self.command(Command::Toggle, at),
            messages::Order::Pause(at) => return self.command(Command::Pause, at),
            messages::Order::Finish(_) if self.take.is_none() => {
                self.last_news = Some(News::Cancelled);
            }
            messages::Order::Finish(at) => return self.command(Command::Stop, at),
            messages::Order::Report => self.tell(self.told.clone()),
        }
        Ok(())
    }

    fn store(&mut self, choice: Choice) {
        let change = |settings: &mut Settings| choice.apply_to(&mut settings.video);
        self.has_lost_choice = Settings::update(&self.place.settings, change).is_err();
        if !self.has_lost_choice {
            pages::send(pages::Request::Reload);
        }
    }

    fn start(&mut self, target: Target, video: Video) -> io::Result<()> {
        if self.take.is_some() {
            return Ok(());
        }
        self.runs += 1;
        self.next_tick = Moment::now();
        let equipment = (self.open)(target.clone(), &video);
        let details = Details {
            target,
            video,
            file_name: self.place.file_name.clone(),
            drafts: self.place.drafts.clone(),
        };
        let reporter = Reporter {
            run: self.runs,
            sender: self.lines.sender.clone(),
        };
        let take = Take::start(details, equipment, reporter, Arc::clone(&self.guard))?;
        self.take = Some(take);
        Ok(())
    }

    fn lose_panel(&mut self, fault: String) -> io::Result<()> {
        if self.take.is_none() {
            self.last_news = Some(News::failed(fault));
            return Ok(());
        }
        self.panel_fault = Some(fault);
        self.command(Command::Stop, Moment::now())
    }

    fn check_space(&mut self, space: Space) -> io::Result<()> {
        let left = space.left(self.take.as_ref().map_or(0, Take::unsaved));
        self.room = left.saturating_sub(SPACE_LEFT_FREE);
        if self.room == 0 {
            return self.command(Command::DiskFull, Moment::now());
        }
        Ok(())
    }

    fn settle(&mut self) {
        let Some((take, outcome)) = self
            .take
            .take_if(|take| take.outcome.is_some())
            .and_then(|take| take.outcome.map(|outcome| (take, outcome)))
        else {
            return;
        };
        let news = take.last_news(outcome);
        let is_cancelled = take.is_cancelled;
        self.threads.extend(take.leave());
        self.last_news = match (news, self.panel_fault.take()) {
            (News::Deleted | News::Cancelled, Some(fault)) => Some(News::failed(fault)),
            (News::Deleted | News::Cancelled, None) if is_cancelled => None,
            (News::Saved { files, kept, .. }, Some(_)) => Some(News::Saved {
                files,
                ending: Ending::Broken,
                kept,
            }),
            (news, _) => Some(news),
        };
    }

    fn show(&mut self) {
        let news = self.take.as_ref().map_or(News::Waiting, Take::news);
        if news != self.told {
            self.told = news.clone();
            self.tell(news);
        }
        let status = self.status();
        let is_known = self.shown.is_some_and(|shown| {
            let look = |status: Status| (status.stage, status.time, status.room, status.warning);
            look(shown) == look(status)
        });
        if !is_known {
            self.shown = Some(status);
            self.lines.panel.show(status);
        }
    }

    fn status(&self) -> Status {
        let take = self.take.as_ref();
        let (time, bytes) = take.map(Take::recorded).unwrap_or_default();
        let warning = take.and_then(|take| take.warning);
        Status {
            stage: take.map_or(Stage::Choosing, Take::stage),
            time: MediaTime(time.0 - time.0 % SECOND),
            bytes,
            room: self.room,
            warning: warning.or(self.has_lost_choice.then_some(Warning::NotStored)),
        }
    }

    fn tell(&self, news: News) {
        let _ = self.lines.agent.send(news);
    }
}

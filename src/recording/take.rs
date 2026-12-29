use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use windows::Win32::Media::MediaFoundation::MF_E_TOPO_CODEC_NOT_FOUND;
use windows_core::{Error, HRESULT};

use crate::geometry::Bounds;
use crate::recording::awake::Awake;
use crate::recording::capture::{Target, display_of};
use crate::recording::director::{
    Action, Command, Director, Event, Failure, Input, Opening, Outcome, Part, Reason, Request,
    State, Warning as Fault,
};
use crate::recording::guard::Guard;
use crate::recording::hardware::Equipment;
use crate::recording::inbox::{Report, Reporter};
use crate::recording::media::describe;
use crate::recording::messages::{Ending, News};
use crate::recording::panel::{Stage, Warning};
use crate::recording::timeline::{MediaTime, Moment, SECOND};
use crate::recording::video_thread::{Order, VideoThread};
use crate::recording::writer::{self, Intake, Pipe, Series, Writer, pipe};
use crate::settings::video::Video;
use crate::texts::Texts;
use crate::{desktop, library};

const LONG_SAVING: i64 = SECOND;

pub struct Details {
    pub target: Target,
    pub video: Video,
    pub file_name: String,
    pub drafts: PathBuf,
}

struct Reel {
    file: Opening,
    pipe: Pipe,
    draft: Option<PathBuf>,
}

impl Reel {
    fn is_unsaved(&self) -> bool {
        self.draft.is_some() && self.pipe.progress().bytes > 0
    }
}

pub struct Take {
    pub warning: Option<Warning>,
    pub outcome: Option<Outcome>,
    pub is_cancelled: bool,
    details: Details,
    reporter: Reporter,
    guard: Arc<Guard>,
    awake: Option<Awake>,
    director: Director,
    video_thread: VideoThread,
    writers: Vec<JoinHandle<()>>,
    mixer: Option<Opening>,
    fresh: Option<(Pipe, Option<Intake>)>,
    series: Option<Series>,
    reels: Vec<Reel>,
    saved: Vec<PathBuf>,
    loss: Option<Ending>,
    was_running: bool,
    changed: Moment,
}

impl Take {
    pub fn start(
        details: Details,
        equipment: impl Equipment,
        reporter: Reporter,
        guard: Arc<Guard>,
    ) -> io::Result<Self> {
        let request = Request {
            sources: Vec::new(),
            ..Request::new(&details.video, true)
        };
        let now = Moment::now();
        let (director, actions) = Director::start(request, now);
        let mut take = Self {
            warning: None,
            outcome: None,
            is_cancelled: false,
            details,
            video_thread: VideoThread::start(equipment, reporter.clone())?,
            reporter,
            guard,
            awake: Awake::new(),
            director,
            writers: Vec::new(),
            mixer: None,
            fresh: None,
            series: None,
            reels: Vec::new(),
            saved: Vec::new(),
            loss: None,
            was_running: false,
            changed: now,
        };
        take.carry_out(actions)?;
        Ok(take)
    }

    pub const fn run(&self) -> u32 {
        self.reporter.run
    }

    pub const fn state(&self) -> State {
        self.director.state()
    }

    pub fn stage(&self) -> Stage {
        let is_long = Moment::now().0 - self.changed.0 >= LONG_SAVING;
        match self.state() {
            State::Finishing if is_long => Stage::Saving,
            state => Stage::Running(state),
        }
    }

    pub fn recorded(&self) -> (MediaTime, u64) {
        let reels = self.reels.iter();
        let counted = reels.filter(|reel| self.director.has_file(reel.file));
        let progress = counted.map(|reel| reel.pipe.progress());
        progress.fold((MediaTime(0), 0), |(time, bytes), file| {
            (MediaTime(time.0 + file.time.0), bytes + file.bytes)
        })
    }

    pub fn unsaved(&self) -> u64 {
        let unsaved = self.reels.iter().filter(|reel| reel.is_unsaved());
        unsaved.map(|reel| reel.pipe.progress().bytes).sum()
    }

    pub fn kept(&self) -> Option<PathBuf> {
        let mut unsaved = self.reels.iter().filter(|reel| reel.is_unsaved());
        unsaved.find_map(|reel| reel.draft.clone())
    }

    pub fn news(&self) -> News {
        match self.state() {
            State::Finishing => News::Saving,
            _ if !self.director.has_begun() => News::Waiting,
            State::Paused => News::Paused,
            _ => News::Recording,
        }
    }

    pub fn last_news(&self, outcome: Outcome) -> News {
        let kept = self.kept();
        let failed = |reason| News::Failed {
            reason: words_of(reason),
            kept: kept.clone(),
        };
        let saved = |ending| News::Saved {
            files: self.saved.clone(),
            ending: self.loss.unwrap_or(ending),
            kept: kept.clone(),
        };
        match outcome {
            Outcome::Saved(reason) => saved(self.cause_of(reason).into()),
            Outcome::Failed(reason) if self.saved.is_empty() => failed(self.cause_of(reason)),
            Outcome::Failed(reason) => saved(self.cause_of(reason).into()),
            Outcome::Dropped if !self.saved.is_empty() => saved(Ending::Asked),
            Outcome::Dropped if kept.is_some() => failed(Reason::Late(Part::File)),
            Outcome::Dropped if self.was_running => News::Deleted,
            Outcome::Dropped => News::Cancelled,
        }
    }

    #[cfg(test)]
    pub fn holds_display(&self) -> bool {
        self.awake.as_ref().is_some_and(Awake::holds_display)
    }

    pub fn leave(self) -> Vec<JoinHandle<()>> {
        let mut threads = self.writers;
        threads.push(self.video_thread.leave());
        threads
    }

    pub fn notice(&mut self, report: Report) -> io::Result<()> {
        match report {
            Report::Created { file, draft } => {
                self.note_draft(file, Some(draft));
                self.handle(Input::Event(Event::Ready(file)))
            }
            Report::Event(event) => self.handle(Input::Event(event)),
            Report::Command(command, at) => self.command(command, at),
            Report::Saved { file, place, loss } => {
                self.note_draft(file, None);
                self.saved.push(place);
                self.loss = self.loss.or(loss);
                self.handle(Input::Event(Event::Saved(file)))
            }
        }
    }

    pub fn command(&mut self, command: Command, at: Moment) -> io::Result<()> {
        self.handle(Input::Command(command, at))
    }

    pub fn tick(&mut self, now: Moment) -> io::Result<()> {
        self.advance(Input::Tick, now)
    }

    fn note_draft(&mut self, file: Opening, draft: Option<PathBuf>) {
        if let Some(reel) = self.reels.iter_mut().find(|reel| reel.file == file) {
            reel.draft = draft;
        }
    }

    const fn cause_of(&self, reason: Reason) -> Reason {
        match (reason, &self.details.target) {
            (Reason::Lost(Part::Picture, Failure::Gone), Target::Window(_)) => Reason::WindowClosed,
            _ => reason,
        }
    }

    fn handle(&mut self, input: Input) -> io::Result<()> {
        self.advance(input, Moment::now())
    }

    fn advance(&mut self, input: Input, now: Moment) -> io::Result<()> {
        let earlier = self.state();
        let actions = self.director.handle(input, now);
        self.carry_out(actions)?;
        if self.state() != earlier {
            self.guard.note_progress();
            self.changed = now;
        }
        if let Some(awake) = &mut self.awake {
            awake.hold_display(self.director.state() != State::Paused);
        }
        Ok(())
    }

    fn carry_out(&mut self, actions: Vec<Action>) -> io::Result<()> {
        for action in actions {
            match action {
                Action::Open(opening) => self.open(opening)?,
                Action::Close(opening) => self.video_thread.send(Order::Close(opening)),
                Action::Begin(at) => {
                    self.was_running = true;
                    self.video_thread.send(Order::Begin(at));
                }
                Action::Pause(at) => self.video_thread.send(Order::Pause(at)),
                Action::Resume(at) => self.video_thread.send(Order::Resume(at)),
                Action::End(at) => {
                    self.video_thread.send(Order::End(at));
                    self.fresh = None;
                    if let Some(mixer) = self.mixer.take() {
                        self.reporter.event(Event::Drained(mixer));
                    }
                }
                Action::Save(file, end) => self.order(file, writer::Order::Save(end)),
                Action::Discard(file) => {
                    self.order(file, writer::Order::Discard);
                    self.reels.retain(|reel| reel.file != file);
                    self.fresh = None;
                    if !self.director.has_begun() {
                        self.series = None;
                    }
                }
                Action::Warn(fault) => self.warn(fault),
                Action::Restored(_) => self.warning = None,
                Action::Quit(outcome) => self.outcome = Some(outcome),
            }
        }
        Ok(())
    }

    fn open(&mut self, opening: Opening) -> io::Result<()> {
        match opening.part {
            Part::Picture => self.video_thread.send(Order::OpenPicture(opening)),
            Part::Encoder => {
                let pipe = self.fresh_pipe().0.clone();
                self.video_thread.send(Order::OpenEncoder(opening, pipe));
            }
            Part::Mixer => {
                self.mixer = Some(opening);
                self.reporter.event(Event::Ready(opening));
            }
            Part::File => self.open_file(opening)?,
            Part::Source(_) => {}
        }
        Ok(())
    }

    fn fresh_pipe(&mut self) -> &mut (Pipe, Option<Intake>) {
        self.fresh.get_or_insert_with(|| {
            let (pipe, intake) = pipe();
            (pipe, Some(intake))
        })
    }

    fn open_file(&mut self, file: Opening) -> io::Result<()> {
        let (pipe, intake) = self.fresh_pipe();
        let (pipe, Some(intake)) = (pipe.clone(), intake.take()) else {
            return Ok(());
        };
        let series = self.series.as_ref().map_or_else(Series::new, Series::next);
        let title = title_of(&self.details.target);
        let writer = Writer {
            file,
            name: library::file_name(&self.details.file_name, &title, &library::Moment::now()),
            series: series.clone(),
            drafts: self.details.drafts.clone(),
            folder: self.details.video.folder.clone(),
            intake,
            reporter: self.reporter.clone(),
            guard: Arc::clone(&self.guard),
        };
        self.writers.push(writer.start()?);
        self.series = Some(series);
        self.reels.push(Reel {
            file,
            pipe,
            draft: None,
        });
        Ok(())
    }

    fn order(&self, file: Opening, order: writer::Order) {
        if let Some(reel) = self.reels.iter().find(|reel| reel.file == file) {
            let _ = reel.pipe.orders.send(order);
        }
    }

    fn warn(&mut self, fault: Fault) {
        self.warning = match fault {
            Fault::NextFile(_) => Some(Warning::NextFile),
            Fault::FileLost(..) => Some(Warning::FileLost),
            Fault::SourceLost(..) => self.warning,
        };
    }
}

fn title_of(target: &Target) -> String {
    let origin = Bounds::default();
    let windows = desktop::windows(&origin);
    let area = match target {
        Target::Window(handle) => {
            let window = windows.iter().find(|window| window.handle == *handle);
            return window.map_or_else(String::new, |window| window.title.clone());
        }
        Target::Region(area) => Some(*area),
        Target::Screen(_) => display_of(target).map(|display| display.bounds),
    };
    let area = area.unwrap_or_default().relative_to(&origin);
    desktop::title_in(&windows, &area).to_owned()
}

fn words_of(reason: Reason) -> String {
    let texts = &Texts::current().video;
    let ending = texts.ending(reason.into());
    match reason {
        Reason::Lost(_, Failure::Broken(code)) if code == MF_E_TOPO_CODEC_NOT_FOUND.0 => {
            texts.no_compression.to_owned()
        }
        Reason::Lost(Part::Picture, Failure::Silent) => texts.no_pictures.to_owned(),
        Reason::Lost(_, Failure::Broken(code)) => {
            format!("{ending}\n{}", describe(&Error::from(HRESULT(code))))
        }
        _ => ending.to_owned(),
    }
}

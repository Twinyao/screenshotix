use std::mem;

use crate::recording::director::{
    Action, Condition, Director, Failure, Member, Opening, Outcome, Part, Reason, State, Warning,
};
use crate::recording::timeline::{MediaTime, Moment, SECOND};

const DRAINING_PATIENCE: i64 = 5 * SECOND;
const SAVING_PATIENCE: i64 = 50 * SECOND;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Draining,
    Saving,
    Saved,
    Empty,
    Failed(Reason),
}

#[derive(Debug)]
pub(super) struct Ending {
    file: Opening,
    end: MediaTime,
    parts: Vec<Opening>,
    undrained: Vec<Opening>,
    stage: Stage,
    since: i64,
}

impl Director {
    pub(super) fn end_file(&mut self, at: Moment) {
        let end = self.end_timeline(at);
        if end.0 == 0 {
            self.discard_file();
            return;
        }
        let Some(file) = self.take_member(Part::File) else {
            return;
        };
        let is_working_on_it = |member: &mut Member| {
            matches!(member.opening.part, Part::Encoder | Part::Mixer)
                && member.condition != Condition::Lost
        };
        let parts: Vec<Opening> = self
            .members
            .extract_if(.., is_working_on_it)
            .map(|member| member.opening)
            .collect();
        self.recorded += end.0;
        self.endings.push(Ending {
            file: file.opening,
            end,
            undrained: parts.clone(),
            parts,
            stage: Stage::Draining,
            since: self.awake,
        });
    }

    pub fn has_file(&self, file: Opening) -> bool {
        let is_open = self.members.iter().any(|member| member.opening == file);
        let mut ended = self.endings[self.set_aside..].iter();
        is_open || ended.any(|ending| ending.file == file)
    }

    pub(super) fn lose_while_ending(&mut self, opening: Opening, failure: Failure) {
        let unsaved = self.endings.iter().position(|ending| {
            ending.file == opening && matches!(ending.stage, Stage::Draining | Stage::Saving)
        });
        match unsaved {
            Some(index) if failure == Failure::Silent => self.settle(index, Stage::Empty),
            Some(index) => self.fail_file(index, Reason::Lost(Part::File, failure)),
            None => self.note_drained(opening),
        }
    }

    pub(super) fn note_drained(&mut self, opening: Opening) {
        for ending in &mut self.endings {
            ending.undrained.retain(|part| *part != opening);
        }
    }

    pub(super) fn note_saving(&mut self, file: Opening) {
        for ending in &mut self.endings {
            if ending.file == file && ending.stage == Stage::Saving {
                ending.since = self.awake;
            }
        }
    }

    pub(super) fn note_saved(&mut self, file: Opening) {
        let waiting = self.endings.iter().position(|ending| {
            ending.file == file
                && matches!(ending.stage, Stage::Saving | Stage::Failed(Reason::Late(_)))
        });
        let Some(index) = waiting else {
            return;
        };
        if self.endings[index].stage != Stage::Saving {
            self.actions.push(Action::Restored(file));
        }
        self.settle(index, Stage::Saved);
    }

    fn fail_file(&mut self, index: usize, reason: Reason) {
        let file = self.endings[index].file;
        self.settle(index, Stage::Failed(reason));
        let is_last = index >= self.set_aside && index + 1 == self.endings.len();
        let is_told_at_the_end = is_last && self.state == State::Finishing;
        if !is_told_at_the_end {
            self.actions
                .push(Action::Warn(Warning::FileLost(file, reason)));
        }
    }

    fn settle(&mut self, index: usize, stage: Stage) {
        let ending = &mut self.endings[index];
        ending.stage = stage;
        let parts = mem::take(&mut ending.parts);
        self.actions.extend(parts.into_iter().map(Action::Close));
    }

    pub(super) fn bring_files_to_an_end(&mut self) {
        for index in 0..self.endings.len() {
            let ending = &mut self.endings[index];
            let waited = self.awake - ending.since;
            let is_drained = ending.undrained.is_empty() || waited >= DRAINING_PATIENCE;
            if ending.stage == Stage::Draining && is_drained {
                ending.stage = Stage::Saving;
                ending.since = self.awake;
                self.actions.push(Action::Save(ending.file, ending.end));
            } else if ending.stage == Stage::Saving && waited >= SAVING_PATIENCE {
                self.fail_file(index, Reason::Late(Part::File));
            }
        }
    }

    pub(super) fn finish(&mut self) {
        let is_any = |stage| self.endings.iter().any(|ending| ending.stage == stage);
        if is_any(Stage::Draining) {
            return;
        }
        let is_saving = is_any(Stage::Saving);
        let members = mem::take(&mut self.members).into_iter();
        self.actions
            .extend(members.map(|member| Action::Close(member.opening)));
        if !is_saving {
            self.quit();
        }
    }

    fn quit(&mut self) {
        let mut stages = self.endings[self.set_aside..].iter().map(|file| file.stage);
        let is_dropped = stages.len() == 0;
        let outcome = match (stages.rfind(|stage| *stage != Stage::Empty), self.reason) {
            (Some(Stage::Failed(cause)), _) => Outcome::Failed(cause),
            (Some(_), reason) => Outcome::Saved(reason),
            (None, Reason::Asked) if is_dropped => Outcome::Dropped,
            (None, Reason::Asked | Reason::TimeOver) => {
                Outcome::Failed(Reason::Lost(Part::Picture, Failure::Silent))
            }
            (None, reason) => Outcome::Failed(reason),
        };
        self.state = if matches!(outcome, Outcome::Failed(_)) {
            State::Failed
        } else {
            State::Done
        };
        self.actions.push(Action::Quit(outcome));
    }
}

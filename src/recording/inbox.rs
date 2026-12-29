use std::path::PathBuf;
use std::sync::mpsc::Sender;

use crate::recording::director::{Command, Event, Opening};
use crate::recording::messages::Ending;
use crate::recording::space::Space;
use crate::recording::timeline::Moment;
use crate::recording::{messages, panel};
use crate::settings::video::Compression;

#[derive(Debug)]
pub enum Message {
    Panel(panel::Order, Moment),
    PanelGone(String),
    Agent(messages::Order),
    System(Command, Moment),
    Offers(Vec<Compression>),
    Space(Space),
    Part(u32, Report),
}

#[derive(Debug)]
pub enum Report {
    Created {
        file: Opening,
        draft: PathBuf,
    },
    Event(Event),
    Command(Command, Moment),
    Saved {
        file: Opening,
        place: PathBuf,
        loss: Option<Ending>,
    },
}

#[derive(Clone)]
pub struct Reporter {
    pub run: u32,
    pub sender: Sender<Message>,
}

impl Reporter {
    pub fn created(&self, file: Opening, draft: PathBuf) {
        self.send(Report::Created { file, draft });
    }

    pub fn event(&self, event: Event) {
        self.send(Report::Event(event));
    }

    pub fn command(&self, command: Command) {
        self.send(Report::Command(command, Moment::now()));
    }

    pub fn saved(&self, file: Opening, place: PathBuf, loss: Option<Ending>) {
        self.send(Report::Saved { file, place, loss });
    }

    fn send(&self, report: Report) {
        let _ = self.sender.send(Message::Part(self.run, report));
    }
}

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread::{self, Builder};
use std::time::Duration;

use crate::recording::draft::{drive_of, free_space};
use crate::recording::inbox::Message;

const PERIOD: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub drafts: u64,
    pub other_drive: Option<u64>,
}

impl Space {
    fn of(drafts: &Path, folder: &Path) -> Self {
        let free = |folder| free_space(folder).unwrap_or(u64::MAX);
        let is_same_drive = drive_of(drafts).ok() == drive_of(folder).ok();
        Self {
            drafts: free(drafts),
            other_drive: (!is_same_drive).then(|| free(folder)),
        }
    }

    pub fn left(&self, recorded: u64) -> u64 {
        let for_the_copy = self
            .other_drive
            .map_or(u64::MAX, |free| free.saturating_sub(recorded));
        self.drafts.min(for_the_copy)
    }
}

pub fn watch(drafts: PathBuf, folder: PathBuf, sender: Sender<Message>) -> io::Result<()> {
    Builder::new().spawn(move || {
        while sender
            .send(Message::Space(Space::of(&drafts, &folder)))
            .is_ok()
        {
            thread::sleep(PERIOD);
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn copy_on_another_drive_needs_space_for_everything_recorded() {
        let space = |other_drive| Space {
            drafts: 1_000,
            other_drive,
        };
        assert_eq!(space(None).left(400), 1_000);
        assert_eq!(space(Some(5_000)).left(400), 1_000);
        assert_eq!(space(Some(700)).left(400), 300);
        assert_eq!(space(Some(300)).left(400), 0);
    }

    #[test]
    fn space_is_reported_until_nobody_listens() {
        let place = tempfile::tempdir().unwrap();
        let (sender, messages) = channel();
        let folder = place.path().join("later");
        watch(place.path().to_owned(), folder, sender).unwrap();
        let Message::Space(space) = messages.recv().unwrap() else {
            panic!("no space");
        };
        assert!(space.drafts > 0);
        assert_eq!(space.other_drive, None);
    }
}

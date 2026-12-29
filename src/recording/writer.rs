use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::{Builder, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::ERROR_INVALID_DATA;
use windows_core::Error;
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;

use crate::NAME;
use crate::recording::container::{Container, Formats};
use crate::recording::director::{Command, Event, Failure, Opening};
use crate::recording::draft::{Draft, EXTENSION, Saved};
use crate::recording::guard::Guard;
use crate::recording::inbox::Reporter;
use crate::recording::messages::Ending;
use crate::recording::packet::{Packet, VideoFormat};
use crate::recording::timeline::MediaTime;

const ORDERS_POLL: Duration = Duration::from_millis(20);

pub enum Order {
    Format(VideoFormat),
    Save(MediaTime),
    Discard,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub packets: u64,
    pub time: MediaTime,
    pub bytes: u64,
}

#[derive(Clone)]
pub struct Pipe {
    pub packets: Sender<Packet>,
    pub orders: Sender<Order>,
    progress: Arc<Mutex<Progress>>,
}

impl Pipe {
    pub fn progress(&self) -> Progress {
        *self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Intake {
    packets: Receiver<Packet>,
    orders: Receiver<Order>,
    progress: Arc<Mutex<Progress>>,
}

pub fn pipe() -> (Pipe, Intake) {
    let ((packets, stored), (orders, obeyed)) = (channel(), channel());
    let progress = Arc::default();
    let pipe = Pipe {
        packets,
        orders,
        progress: Arc::clone(&progress),
    };
    let intake = Intake {
        packets: stored,
        orders: obeyed,
        progress,
    };
    (pipe, intake)
}

#[derive(Clone)]
pub struct Series {
    name: Arc<OnceLock<String>>,
    part: u32,
}

impl Series {
    pub fn new() -> Self {
        Self {
            name: Arc::default(),
            part: 1,
        }
    }

    pub fn next(&self) -> Self {
        Self {
            name: Arc::clone(&self.name),
            part: self.part + 1,
        }
    }

    fn name_of_part(&self, name: String) -> String {
        match self.name.get() {
            Some(first) => format!("{first} - {}", self.part),
            None => name,
        }
    }
}

pub struct Writer {
    pub file: Opening,
    pub name: String,
    pub series: Series,
    pub drafts: PathBuf,
    pub folder: PathBuf,
    pub intake: Intake,
    pub reporter: Reporter,
    pub guard: Arc<Guard>,
}

impl Writer {
    pub fn start(self) -> io::Result<JoinHandle<()>> {
        Builder::new().spawn(move || {
            if let Err(error) = self.prepare().and_then(|draft| self.work(draft)) {
                self.reporter
                    .event(Event::Lost(self.file, failure_of(error)));
            }
        })
    }

    fn prepare(&self) -> io::Result<Draft> {
        self.prove_writable()?;
        let name = self.series.name_of_part(self.name.clone());
        let draft = Draft::create(&self.drafts, &name)?;
        self.series.name.get_or_init(|| draft.name());
        self.reporter.created(self.file, draft.file().to_owned());
        Ok(draft)
    }

    fn prove_writable(&self) -> io::Result<()> {
        let (process, run, file) = (process::id(), self.reporter.run, self.file.number);
        let probe = format!("{NAME}-{process}-{run}-{file}.part");
        fs::create_dir_all(&self.folder)?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(self.folder.join(probe))
            .map(drop)
    }

    fn work(&self, draft: Draft) -> io::Result<()> {
        let mut container = None;
        loop {
            let packet = self.intake.packets.recv_timeout(ORDERS_POLL);
            let end = match self.intake.orders.try_recv() {
                Ok(Order::Format(format)) => {
                    let formats = Formats {
                        video: Some(format),
                        audio: None,
                    };
                    drop(container.take());
                    container = Some(Container::create(draft.open()?, formats));
                    None
                }
                Ok(Order::Save(end)) => Some(end),
                Ok(Order::Discard) => {
                    drop(container);
                    return draft.discard();
                }
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return Ok(()),
            };
            for packet in packet.into_iter().chain(self.rest_before(end)) {
                self.write(container.as_mut(), packet)?;
                if end.is_some() {
                    self.guard.note_progress();
                }
            }
            if let Some(end) = end {
                return self.save(draft, container, end);
            }
        }
    }

    fn rest_before(&self, end: Option<MediaTime>) -> impl Iterator<Item = Packet> {
        end.into_iter().flat_map(|_| self.intake.packets.try_iter())
    }

    fn write(&self, container: Option<&mut Container<File>>, packet: Packet) -> io::Result<()> {
        let container = container.ok_or(ErrorKind::InvalidInput)?;
        let (track, time) = (packet.track, packet.time);
        match container.write(packet) {
            Err(error) if is_full(&error) => self.reporter.command(Command::DiskFull),
            result => result?,
        }
        {
            let progress = self.intake.progress.lock();
            let mut progress = progress.unwrap_or_else(PoisonError::into_inner);
            progress.packets += 1;
            progress.time = progress.time.max(time);
            progress.bytes = container.length();
        }
        self.reporter.event(Event::Written(self.file, track));
        Ok(())
    }

    fn save(
        &self,
        draft: Draft,
        container: Option<Container<File>>,
        end: MediaTime,
    ) -> io::Result<()> {
        let note_saving = || {
            self.guard.note_progress();
            self.reporter.event(Event::Saving(self.file));
        };
        note_saving();
        let Some(container) = container.filter(|container| container.length() > 0) else {
            self.reporter.event(Event::Lost(self.file, Failure::Silent));
            return draft.discard();
        };
        let loss = container.finish(end)?;
        note_saving();
        let Saved { file, leftover } = draft.move_to(&self.folder, EXTENSION, note_saving)?;
        let loss = loss.as_ref().map(ending_of);
        self.reporter.saved(self.file, file, loss);
        leftover.map_or(Ok(()), Draft::discard)
    }
}

fn failure_of(error: io::Error) -> Failure {
    let code = match error.raw_os_error() {
        Some(_) => Error::from(error).code(),
        None => ERROR_INVALID_DATA.to_hresult(),
    };
    Failure::Broken(code.0)
}

fn ending_of(loss: &io::Error) -> Ending {
    if is_full(loss) {
        Ending::DiskFull
    } else {
        Ending::Broken
    }
}

fn is_full(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded
    )
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use tempfile::TempDir;

    use super::*;
    use crate::recording::container::samples::{FPS, picture};
    use crate::recording::director::Part;
    use crate::recording::draft::orphans;
    use crate::recording::guard::testing::quick_guard;
    use crate::recording::inbox::{Message, Report};
    use crate::recording::timeline::SECOND;
    use crate::settings::video::Codec;

    const FILE: Opening = Opening {
        part: Part::File,
        number: 4,
    };
    const PATIENCE: Duration = Duration::from_secs(20);
    const FORMAT: VideoFormat = VideoFormat {
        codec: Codec::H264,
        width: 1280,
        height: 720,
        fps: FPS,
    };

    struct Rig {
        place: TempDir,
        pipe: Pipe,
        reports: Receiver<Message>,
        thread: JoinHandle<()>,
    }

    impl Rig {
        fn new(series: &Series) -> Self {
            Self::in_place(tempfile::tempdir().unwrap(), series)
        }

        fn in_place(place: TempDir, series: &Series) -> Self {
            Self::watched(place, series, Arc::default())
        }

        fn watched(place: TempDir, series: &Series, guard: Arc<Guard>) -> Self {
            let (pipe, intake) = pipe();
            let (sender, reports) = channel();
            let writer = Writer {
                file: FILE,
                name: "Clip".to_owned(),
                series: series.clone(),
                drafts: place.path().join("drafts"),
                folder: place.path().join("videos"),
                intake,
                reporter: Reporter { run: 1, sender },
                guard,
            };
            let thread = writer.start().unwrap();
            Self {
                place,
                pipe,
                reports,
                thread,
            }
        }

        fn next(&self) -> Report {
            match self.reports.recv().unwrap() {
                Message::Part(1, report) => report,
                other => panic!("{other:?}"),
            }
        }

        fn expect_draft(&self) {
            let report = self.next();
            assert!(matches!(report, Report::Created { file: FILE, draft } if draft.exists()));
        }

        fn send_seconds(&self, seconds: i64) {
            self.pipe.orders.send(Order::Format(FORMAT)).unwrap();
            for index in 0..seconds * i64::from(FPS) {
                let packet = picture(Codec::H264, index, FPS);
                self.pipe.packets.send(packet).unwrap();
            }
        }

        fn saved(&self) -> PathBuf {
            loop {
                match self.next() {
                    Report::Saved {
                        file: FILE,
                        place,
                        loss: None,
                    } => return place,
                    Report::Event(Event::Written(..) | Event::Saving(FILE)) => {}
                    other => panic!("{other:?}"),
                }
            }
        }
    }

    fn count(place: &TempDir, folder: &str) -> usize {
        fs::read_dir(place.path().join(folder)).unwrap().count()
    }

    #[test]
    fn packets_in_the_queue_are_still_saved() {
        let rig = Rig::new(&Series::new());
        rig.expect_draft();
        rig.send_seconds(5);
        rig.pipe
            .orders
            .send(Order::Save(MediaTime(5 * SECOND)))
            .unwrap();
        let file = rig.saved();
        assert_eq!(file, rig.place.path().join("videos").join("Clip.mp4"));
        let progress = rig.pipe.progress();
        assert_eq!(progress.packets, 5 * u64::from(FPS));
        assert_eq!(progress.time.0, 5 * SECOND - SECOND / i64::from(FPS));
        assert!(fs::metadata(file).unwrap().len() > progress.bytes / 2);
        rig.thread.join().unwrap();
        assert_eq!(count(&rig.place, "drafts"), 0);
    }

    #[test]
    fn next_parts_carry_the_name_of_the_first_file() {
        let first = Series::new();
        let rig = Rig::new(&first);
        rig.expect_draft();
        let mut place = rig.place;
        let mut series = first;
        for expected in ["Clip - 2.mp4", "Clip - 3.mp4"] {
            series = series.next();
            let next = Rig::in_place(place, &series);
            next.expect_draft();
            next.send_seconds(1);
            next.pipe
                .orders
                .send(Order::Save(MediaTime(SECOND)))
                .unwrap();
            assert!(next.saved().ends_with(expected));
            next.thread.join().unwrap();
            place = next.place;
        }
    }

    #[test]
    fn discarded_file_leaves_nothing() {
        let rig = Rig::new(&Series::new());
        rig.expect_draft();
        rig.send_seconds(3);
        rig.pipe.orders.send(Order::Discard).unwrap();
        while !rig.thread.is_finished() {
            std::thread::yield_now();
        }
        assert_eq!(count(&rig.place, "drafts"), 0);
    }

    #[test]
    fn file_without_a_picture_leaves_nothing() {
        for has_format in [false, true] {
            let rig = Rig::new(&Series::new());
            rig.expect_draft();
            if has_format {
                rig.send_seconds(0);
            }
            rig.pipe
                .orders
                .send(Order::Save(MediaTime(SECOND)))
                .unwrap();
            let reports = [rig.next(), rig.next()];
            assert!(
                matches!(
                    reports,
                    [
                        Report::Event(Event::Saving(FILE)),
                        Report::Event(Event::Lost(FILE, Failure::Silent)),
                    ]
                ),
                "{reports:?}"
            );
            rig.thread.join().unwrap();
            assert_eq!(count(&rig.place, "drafts"), 0);
            assert_eq!(count(&rig.place, "videos"), 0);
        }
    }

    #[test]
    fn packets_of_a_running_recording_do_not_hide_a_hang() {
        let (guard, hangs) = quick_guard();
        let rig = Rig::watched(tempfile::tempdir().unwrap(), &Series::new(), guard);
        rig.expect_draft();
        rig.send_seconds(1);
        let start = Instant::now();
        let mut index = i64::from(FPS);
        while hangs.try_recv().is_err() {
            assert!(start.elapsed() < PATIENCE);
            let packet = picture(Codec::H264, index, FPS);
            rig.pipe.packets.send(packet).unwrap();
            index += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn fault_that_windows_does_not_know_is_not_called_a_crash() {
        for (error, code) in [
            (ErrorKind::InvalidData.into(), 0x8007_000D_u32),
            (io::Error::from_raw_os_error(5), 0x8007_0005),
        ] {
            assert_eq!(failure_of(error), Failure::Broken(code as i32));
        }
    }

    #[test]
    fn abandoned_file_stays_as_a_draft() {
        let rig = Rig::new(&Series::new());
        rig.expect_draft();
        rig.send_seconds(3);
        let Rig {
            place,
            pipe,
            thread,
            ..
        } = rig;
        while pipe.progress().packets < 3 * u64::from(FPS) {
            std::thread::yield_now();
        }
        drop(pipe);
        thread.join().unwrap();
        assert_eq!(orphans(&place.path().join("drafts")).len(), 1);
    }

    #[test]
    fn forbidden_folder_is_told_before_the_start() {
        let place = tempfile::tempdir().unwrap();
        fs::write(place.path().join("videos"), "a file").unwrap();
        let rig = Rig::in_place(place, &Series::new());
        let report = rig.next();
        assert!(matches!(
            report,
            Report::Event(Event::Lost(FILE, Failure::Broken(_)))
        ));
        assert!(!rig.place.path().join("drafts").exists());
    }

    #[test]
    fn only_a_full_disk_counts_as_full() {
        for kind in [ErrorKind::StorageFull, ErrorKind::QuotaExceeded] {
            assert!(is_full(&kind.into()));
        }
        assert!(!is_full(&ErrorKind::PermissionDenied.into()));
    }
}

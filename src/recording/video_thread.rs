use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::{self, Builder, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
use windows_core::Error;

use crate::recording::capture::{Look, Loss, Picture};
use crate::recording::director::{Command, Event, Failure, Opening};
use crate::recording::hardware::{Equipment, PictureEncoder, Viewer};
use crate::recording::inbox::Reporter;
use crate::recording::priority::Priority;
use crate::recording::signal::{Alarm, Signal};
use crate::recording::timeline::{MILLISECOND, MediaTime, Moment, Pacer, SECOND, Timeline};
use crate::recording::writer::{self, Pipe};

const LONGEST_REST: i64 = 50 * MILLISECOND;
const DRAINING_LIMIT: Duration = Duration::from_secs(4);
const RESTORING_LIMIT: Duration = Duration::from_secs(3);
const RESTORING_POLL: Duration = Duration::from_millis(100);
const LONGEST_QUEUE: u64 = 5;

pub enum Order {
    OpenPicture(Opening),
    OpenEncoder(Opening, Pipe),
    Close(Opening),
    Begin(Moment),
    Pause(Moment),
    Resume(Moment),
    End(Moment),
}

pub struct VideoThread {
    orders: Sender<Order>,
    wake: Arc<Signal>,
    thread: JoinHandle<()>,
}

impl VideoThread {
    pub fn start<E: Equipment>(equipment: E, reporter: Reporter) -> io::Result<Self> {
        let (orders, inbox) = channel();
        let (wake, alarm) = (Arc::new(Signal::passing()?), Alarm::new()?);
        let signal = Arc::clone(&wake);
        let thread = Builder::new().spawn(move || {
            let _priority = Priority::for_capture();
            Filming::new(equipment, reporter).run(&inbox, &signal, &alarm);
        })?;
        Ok(Self {
            orders,
            wake,
            thread,
        })
    }

    pub fn send(&self, order: Order) {
        let _ = self.orders.send(order);
        self.wake.set();
    }

    pub fn leave(self) -> JoinHandle<()> {
        drop(self.orders);
        self.wake.set();
        self.thread
    }
}

struct Output<T> {
    opening: Opening,
    encoder: T,
    pipe: Pipe,
    encoded: u64,
}

struct Running {
    timeline: Timeline,
    pacer: Pacer,
    frame: i64,
    key_from: Option<MediaTime>,
}

struct Filming<E: Equipment> {
    equipment: E,
    reporter: Reporter,
    viewer: Option<(Opening, E::Viewer)>,
    picture: Option<Picture>,
    wanted: Option<(Opening, Pipe)>,
    output: Option<Output<E::Encoder>>,
    running: Option<Running>,
    is_ended: bool,
}

impl<E: Equipment> Filming<E> {
    const fn new(equipment: E, reporter: Reporter) -> Self {
        Self {
            equipment,
            reporter,
            viewer: None,
            picture: None,
            wanted: None,
            output: None,
            running: None,
            is_ended: false,
        }
    }

    fn run(mut self, orders: &Receiver<Order>, wake: &Signal, alarm: &Alarm) {
        loop {
            loop {
                match orders.try_recv() {
                    Ok(order) => self.obey(order),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            self.open_encoder();
            self.drain();
            self.film(Moment::now());
            alarm.wait(self.rest_from(Moment::now()), wake);
        }
    }

    fn obey(&mut self, order: Order) {
        match order {
            Order::OpenPicture(opening) => self.open_viewer(opening),
            Order::OpenEncoder(opening, pipe) => self.wanted = Some((opening, pipe)),
            Order::Close(opening) => self.close(opening),
            Order::Begin(at) => self.begin(at),
            Order::Pause(at) => {
                if let Some(running) = &mut self.running {
                    running.timeline.pause(at);
                }
            }
            Order::Resume(at) => {
                if let Some(running) = &mut self.running {
                    running.timeline.resume(at);
                    running.key_from = Some(running.timeline.elapsed(at));
                }
            }
            Order::End(at) => self.end(at),
        }
    }

    fn open_viewer(&mut self, opening: Opening) {
        let start = Instant::now();
        let opened = loop {
            match self.equipment.open_viewer() {
                Err(Loss::Minimized) if start.elapsed() < RESTORING_LIMIT => {
                    thread::sleep(RESTORING_POLL);
                }
                opened => break opened,
            }
        };
        match opened {
            Ok(viewer) => {
                self.picture = Some(viewer.picture().clone());
                self.viewer = Some((opening, viewer));
                self.match_rate();
                self.reporter.event(Event::Ready(opening));
            }
            Err(loss) => self.lose_picture(opening, loss),
        }
    }

    fn open_encoder(&mut self) {
        let Some((_, viewer)) = &self.viewer else {
            return;
        };
        let Some((opening, pipe)) = self.wanted.take() else {
            return;
        };
        match self.equipment.open_encoder(viewer, &pipe.packets) {
            Ok(encoder) => {
                let _ = pipe.orders.send(writer::Order::Format(encoder.format()));
                self.output = Some(Output {
                    opening,
                    encoder,
                    pipe,
                    encoded: 0,
                });
                self.is_ended = false;
                self.match_rate();
                self.reporter.event(Event::Ready(opening));
            }
            Err(error) => self.lose_graphics(opening, &error),
        }
    }

    fn match_rate(&self) {
        if let (Some((_, viewer)), Some(output)) = (&self.viewer, &self.output) {
            viewer.set_rate(output.encoder.format().fps);
        }
    }

    fn close(&mut self, opening: Opening) {
        self.viewer.take_if(|(open, _)| *open == opening);
        self.wanted.take_if(|(open, _)| *open == opening);
        self.output.take_if(|open| open.opening == opening);
    }

    fn begin(&mut self, at: Moment) {
        let Some(output) = &self.output else {
            return;
        };
        let rate = output.encoder.format().fps;
        self.running = Some(Running {
            timeline: Timeline::start(at),
            pacer: Pacer::new(rate),
            frame: SECOND / i64::from(rate),
            key_from: None,
        });
    }

    fn end(&mut self, at: Moment) {
        if let Some(running) = &mut self.running {
            running.timeline.stop(at);
            let end = running.timeline.elapsed(at);
            let last_edges = [end.0 - running.frame, end.0 - 1];
            for edge in last_edges {
                self.encode_until(MediaTime(edge));
            }
        }
        self.running = None;
        self.is_ended = true;
    }

    fn drain(&mut self) {
        let Some(output) = self.output.take_if(|_| self.is_ended) else {
            return;
        };
        let event = match output.encoder.finish(DRAINING_LIMIT) {
            Ok(()) => Event::Drained(output.opening),
            Err(error) => Event::Lost(output.opening, Failure::Broken(error.code().0)),
        };
        self.reporter.event(event);
    }

    fn film(&mut self, now: Moment) {
        if let Some(running) = &self.running {
            let edge = Moment(now.0 - running.frame);
            self.encode_until(running.timeline.elapsed(edge));
        }
        let running = self.running.as_ref();
        if running.is_none_or(|running| running.timeline.is_paused()) {
            self.look(now);
        }
        if let Some(output) = &self.output
            && let Some(error) = output.encoder.failure()
        {
            self.lose_graphics(output.opening, &error);
        }
    }

    fn encode_until(&mut self, edge: MediaTime) {
        let Some(running) = &mut self.running else {
            return;
        };
        let Some(time) = running.pacer.take(edge) else {
            return;
        };
        let is_key = running.key_from.is_some_and(|from| time >= from);
        let shown = running.timeline.moment_of(time);
        self.look(shown.unwrap_or_else(Moment::now));
        let (Some(output), Some(picture)) = (&mut self.output, &self.picture) else {
            return;
        };
        let queue = output
            .encoded
            .saturating_sub(output.pipe.progress().packets);
        if queue > LONGEST_QUEUE * u64::from(output.encoder.format().fps) {
            return;
        }
        match output.encoder.encode(picture, time, is_key) {
            Ok(is_encoded) => {
                output.encoded += u64::from(is_encoded);
                if let Some(running) = self.running.as_mut().filter(|_| is_encoded && is_key) {
                    running.key_from = None;
                }
            }
            Err(error) => {
                let opening = output.opening;
                self.lose_graphics(opening, &error);
            }
        }
    }

    fn look(&mut self, not_after: Moment) {
        let Some((opening, viewer)) = &mut self.viewer else {
            return;
        };
        match viewer.newest(not_after) {
            Ok(Look::Same) => {}
            Ok(Look::New) => self.picture = Some(viewer.picture().clone()),
            Ok(Look::Closed) => {
                self.viewer = None;
                self.reporter.command(Command::WindowClosed);
            }
            Err(loss) => {
                let opening = *opening;
                self.lose_picture(opening, loss);
            }
        }
    }

    fn lose_picture(&mut self, opening: Opening, loss: Loss) {
        self.viewer = None;
        let failure = match loss {
            Loss::DeviceLost => {
                let error = Error::from(DXGI_ERROR_DEVICE_REMOVED);
                if let Some(output) = self.output.take() {
                    self.lose_graphics(output.opening, &error);
                }
                self.equipment.renew();
                Failure::Broken(error.code().0)
            }
            Loss::Gone => Failure::Gone,
            Loss::Forbidden => Failure::Forbidden,
            Loss::Changed | Loss::Minimized | Loss::Silent => Failure::Silent,
            Loss::Broken(code) => Failure::Broken(code),
        };
        self.reporter.event(Event::Lost(opening, failure));
    }

    fn lose_graphics(&mut self, encoder: Opening, error: &Error) {
        let failure = Failure::Broken(error.code().0);
        self.output = None;
        self.equipment.renew();
        self.reporter.event(Event::Lost(encoder, failure));
        if let Some((viewer, _)) = self.viewer.take() {
            self.reporter.event(Event::Lost(viewer, failure));
        }
    }

    fn rest_from(&self, now: Moment) -> i64 {
        let due = self.running.as_ref().and_then(|running| {
            let next = running.timeline.moment_of(running.pacer.next_time())?;
            Some(next.0 + running.frame - now.0)
        });
        due.map_or(LONGEST_REST, |rest| rest.clamp(0, LONGEST_REST))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::Receiver as Inbox;

    use windows::Win32::Foundation::E_FAIL;

    use super::*;
    use crate::recording::director::Part;
    use crate::recording::hardware::testing::{Encoded, Stand};
    use crate::recording::inbox::{Message, Report};
    use crate::recording::writer::{Intake, pipe};

    const FPS: u32 = 10;
    const FRAME: i64 = SECOND / FPS as i64;
    const PICTURE: Opening = opening(Part::Picture, 1);
    const ENCODER: Opening = opening(Part::Encoder, 2);

    const fn opening(part: Part, number: u32) -> Opening {
        Opening { part, number }
    }

    const fn frame(number: i64) -> Moment {
        Moment(number * FRAME)
    }

    struct Rig {
        stand: Stand,
        filming: Filming<Stand>,
        reports: Inbox<Message>,
        _intake: Intake,
    }

    impl Rig {
        fn new() -> Self {
            Self::with(Stand::new(FPS))
        }

        fn with(stand: Stand) -> Self {
            let (sender, reports) = channel();
            let (pipe, intake) = pipe();
            let mut rig = Self {
                filming: Filming::new(stand.clone(), Reporter { run: 1, sender }),
                stand,
                reports,
                _intake: intake,
            };
            rig.obey(Order::OpenEncoder(ENCODER, pipe));
            rig.obey(Order::OpenPicture(PICTURE));
            rig
        }

        fn obey(&mut self, order: Order) {
            self.filming.obey(order);
            self.filming.open_encoder();
        }

        fn film(&mut self, frames: impl IntoIterator<Item = i64>) {
            for number in frames {
                self.filming.film(frame(number));
            }
        }

        fn reports(&self) -> Vec<Report> {
            let reports = self.reports.try_iter().map(|message| match message {
                Message::Part(1, report) => report,
                other => panic!("{other:?}"),
            });
            reports.collect()
        }

        fn events(&self) -> Vec<Event> {
            let reports = self.reports().into_iter();
            let events = reports.filter_map(|report| match report {
                Report::Event(event) => Some(event),
                _ => None,
            });
            events.collect()
        }

        fn times(&self) -> Vec<i64> {
            let state = self.stand.state();
            let times = state.encoded.iter().map(|picture| picture.time.0 / FRAME);
            times.collect()
        }

        fn keys(&self) -> Vec<i64> {
            let state = self.stand.state();
            let keys = state.encoded.iter().filter(|picture| picture.is_key);
            keys.map(|picture| picture.time.0 / FRAME).collect()
        }
    }

    #[test]
    fn encoder_waits_for_the_picture() {
        let rig = Rig::new();
        assert_eq!(rig.events(), [Event::Ready(PICTURE), Event::Ready(ENCODER)]);
    }

    #[test]
    fn every_capture_follows_the_rate_of_the_encoder() {
        let mut rig = Rig::new();
        assert_eq!(rig.stand.state().rates, [FPS]);
        rig.obey(Order::Close(PICTURE));
        rig.obey(Order::OpenPicture(opening(Part::Picture, 5)));
        assert_eq!(rig.stand.state().rates, [FPS, FPS]);
    }

    #[test]
    fn frames_follow_one_frame_behind_up_to_the_end() {
        let mut rig = Rig::new();
        rig.film([98, 99]);
        rig.stand.state().looks.clear();
        rig.obey(Order::Begin(frame(100)));
        rig.film(100..105);
        assert_eq!(rig.times(), [0, 1, 2, 3]);
        assert_eq!(rig.stand.state().looks, [100, 101, 102, 103].map(frame));
        rig.obey(Order::End(Moment(frame(105).0 + 1)));
        assert_eq!(rig.times(), [0, 1, 2, 3, 4, 5]);
        rig.filming.drain();
        assert_eq!(rig.events().last(), Some(&Event::Drained(ENCODER)));
        rig.film(106..110);
        assert_eq!(rig.times().len(), 6);
    }

    #[test]
    fn end_on_the_grid_leaves_no_frame_of_no_length() {
        let mut rig = Rig::new();
        rig.obey(Order::Begin(frame(0)));
        rig.film(0..=5);
        rig.obey(Order::End(frame(5)));
        assert_eq!(rig.times(), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn pause_leaves_no_hole_and_is_followed_by_a_key_frame() {
        let mut rig = Rig::new();
        rig.obey(Order::Begin(frame(0)));
        rig.film(0..5);
        rig.obey(Order::Pause(Moment(frame(4).0 + FRAME / 2)));
        rig.film(5..50);
        assert_eq!(rig.times(), [0, 1, 2, 3, 4]);
        rig.obey(Order::Resume(frame(50)));
        rig.film(50..55);
        assert_eq!(rig.times(), [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(rig.keys(), [5]);
    }

    #[test]
    fn late_thread_skips_frames_instead_of_catching_up() {
        let mut rig = Rig::new();
        rig.obey(Order::Begin(frame(0)));
        rig.film([0, 1, 2, 9, 10]);
        assert_eq!(rig.times(), [0, 1, 8, 9]);
    }

    #[test]
    fn frames_are_left_out_while_the_file_lags_behind() {
        let mut rig = Rig::new();
        rig.obey(Order::Begin(frame(0)));
        rig.film(0..200);
        let most = LONGEST_QUEUE as i64 * i64::from(FPS);
        assert_eq!(rig.times(), (0..=most).collect::<Vec<_>>());
    }

    #[test]
    fn last_picture_stays_while_a_new_one_is_looked_for() {
        let mut rig = Rig::new();
        rig.stand.state().is_changing = true;
        rig.obey(Order::Begin(frame(0)));
        rig.film(0..3);
        rig.stand.state().loss = Some(Loss::Changed);
        rig.film(3..6);
        let pictures = |rig: &Rig| -> Vec<u64> {
            let state = rig.stand.state();
            state
                .encoded
                .iter()
                .map(|encoded| encoded.picture)
                .collect()
        };
        let shown = pictures(&rig);
        assert!(shown[0] < shown[1]);
        assert!(shown[1..].iter().all(|picture| *picture == shown[1]));
        let lost = Event::Lost(PICTURE, Failure::Silent);
        assert_eq!(rig.events().last(), Some(&lost));
        let again = opening(Part::Picture, 5);
        rig.obey(Order::Close(PICTURE));
        rig.obey(Order::OpenPicture(again));
        rig.film(6..8);
        assert!(pictures(&rig)[6] > shown[1]);
        assert_eq!(rig.events(), [Event::Ready(again)]);
        assert_eq!(rig.stand.state().encoders, 1);
    }

    #[test]
    fn lost_card_takes_encoder_and_picture_and_both_come_back() {
        let mut rig = Rig::new();
        rig.obey(Order::Begin(frame(0)));
        rig.film(0..3);
        rig.events();
        rig.stand.state().loss = Some(Loss::DeviceLost);
        rig.film(3..4);
        let failure = Failure::Broken(DXGI_ERROR_DEVICE_REMOVED.0);
        let lost = [ENCODER, PICTURE].map(|opening| Event::Lost(opening, failure));
        assert_eq!(rig.events(), lost);
        assert!(rig.stand.state().renewals > 0);
        let (picture, encoder) = (opening(Part::Picture, 5), opening(Part::Encoder, 6));
        let (pipe, _intake) = pipe();
        rig.obey(Order::End(frame(4)));
        rig.obey(Order::OpenPicture(picture));
        rig.obey(Order::OpenEncoder(encoder, pipe));
        assert_eq!(rig.events(), [Event::Ready(picture), Event::Ready(encoder)]);
        rig.obey(Order::Begin(frame(10)));
        rig.film(10..13);
        let state = rig.stand.state();
        let second = state.encoded.iter().filter(|picture| picture.encoder == 2);
        assert_eq!(second.count(), 2);
    }

    #[test]
    fn failing_encoder_is_told_before_the_picture() {
        let mut rig = Rig::new();
        rig.events();
        rig.stand.state().failure = Some(E_FAIL.into());
        rig.film([1]);
        let failure = Failure::Broken(E_FAIL.0);
        let lost = [ENCODER, PICTURE].map(|opening| Event::Lost(opening, failure));
        assert_eq!(rig.events(), lost);
    }

    #[test]
    fn window_that_is_just_being_restored_is_waited_for() {
        let stand = Stand::new(FPS);
        stand.state().refusals = [Loss::Minimized, Loss::Minimized].into();
        let rig = Rig::with(stand);
        assert_eq!(rig.events(), [Event::Ready(PICTURE), Event::Ready(ENCODER)]);
    }

    #[test]
    fn closed_window_is_told_also_during_a_pause() {
        let mut rig = Rig::new();
        rig.obey(Order::Begin(frame(0)));
        rig.obey(Order::Pause(frame(3)));
        rig.film(0..6);
        rig.stand.state().is_closed = true;
        rig.film(6..8);
        let reports = rig.reports().into_iter();
        let closings =
            reports.filter(|report| matches!(report, Report::Command(Command::WindowClosed, _)));
        assert_eq!(closings.count(), 1);
    }

    #[test]
    fn start_again_keeps_the_picture_and_takes_a_new_encoder() {
        let mut rig = Rig::new();
        rig.obey(Order::Begin(frame(0)));
        rig.film(0..5);
        let encoder = opening(Part::Encoder, 5);
        let (pipe, _intake) = pipe();
        rig.obey(Order::End(frame(5)));
        rig.obey(Order::Close(ENCODER));
        rig.obey(Order::OpenEncoder(encoder, pipe));
        rig.filming.drain();
        rig.obey(Order::Begin(frame(20)));
        rig.film(20..22);
        let state = rig.stand.state();
        assert_eq!((state.viewers, state.encoders), (1, 2));
        let first = Encoded {
            encoder: 2,
            time: MediaTime(0),
            ..state.encoded[5]
        };
        assert_eq!(state.encoded[5..], [first]);
    }

    #[test]
    fn thread_ends_when_it_is_left() {
        let (sender, reports) = channel();
        let thread = VideoThread::start(Stand::new(FPS), Reporter { run: 1, sender }).unwrap();
        thread.send(Order::OpenPicture(PICTURE));
        assert!(matches!(
            reports.recv().unwrap(),
            Message::Part(1, Report::Event(Event::Ready(PICTURE)))
        ));
        thread.leave().join().unwrap();
        assert!(reports.recv().is_err());
    }
}

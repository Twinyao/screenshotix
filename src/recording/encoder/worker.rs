use std::collections::VecDeque;
use std::mem;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::E_ABORT;
use windows::Win32::Media::MediaFoundation::{
    IMFMediaEventGenerator, IMFSample, METransformDrainComplete, METransformHaveOutput,
    METransformNeedInput, MF_E_INVALIDREQUEST, MF_E_NOTACCEPTING, MF_E_TOPO_CODEC_NOT_FOUND,
    MF_EVENT_FLAG_NONE, MF_EVENT_TYPE,
};
use windows_core::{Error, Result};

use super::listing::{Candidate, candidate};
use super::pool::{Canvas, POOL_SIZE, Pool};
use super::readback::Readback;
use super::transform::Transform;
use crate::recording::gpu::{Adapter, Device};
use crate::recording::media::Movable;
use crate::recording::packet::Packet;
use crate::recording::plan::Plan;
use crate::recording::priority::{Priority, WorkQueue};
use crate::recording::timeline::{MediaTime, SECOND};
use crate::settings::video::{Codec, Maker};

const READBACK_POLL: Duration = Duration::from_millis(1);
const READY_SAMPLES: usize = 2;
const REST_LIMIT: Duration = Duration::from_secs(1);

pub(super) struct Picture<T> {
    pub content: T,
    pub time: MediaTime,
    pub is_key: bool,
}

impl<T> Picture<T> {
    pub fn with<U>(&self, content: U) -> Picture<U> {
        Picture {
            content,
            time: self.time,
            is_key: self.is_key,
        }
    }
}

impl Picture<Canvas> {
    fn into_sample(self) -> Picture<IMFSample> {
        Picture {
            time: self.time,
            is_key: self.is_key,
            content: self.content.into_sample(),
        }
    }
}

pub(super) enum Message {
    InputWanted,
    OutputReady,
    Drained,
    Failed(Error),
    Picture(Picture<Canvas>),
    Finish,
    Cancel,
}

pub(super) enum Stage {
    Ready(Pool),
    Ended(Result<()>),
}

pub(super) struct Outlet {
    packets: Mutex<Option<Sender<Packet>>>,
    failure: OnceLock<Error>,
}

impl Outlet {
    pub fn new(packets: Sender<Packet>) -> Self {
        Self {
            packets: Mutex::new(Some(packets)),
            failure: OnceLock::new(),
        }
    }

    fn send(&self, packet: Packet) {
        let packets = self.packets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(packets) = packets.as_ref() {
            let _ = packets.send(packet);
        }
    }

    pub fn close(&self) {
        self.packets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }

    pub fn fail(&self, error: Error) {
        let _ = self.failure.set(error);
        self.close();
    }

    pub fn failure(&self) -> Option<Error> {
        self.failure.get().cloned()
    }
}

pub(super) struct Job {
    pub plan: Plan,
    pub is_through_memory: bool,
    pub device: Device,
    places: Vec<Option<Adapter>>,
}

impl Job {
    pub fn new(plan: Plan, is_through_memory: bool, device: &Device, adapters: &[Adapter]) -> Self {
        let others = adapters.iter().filter(|_| is_through_memory);
        let places = match plan.compression.maker {
            Maker::Processor => vec![None],
            maker => [&device.adapter]
                .into_iter()
                .chain(others)
                .filter(|adapter| adapter.maker == Some(maker))
                .map(|adapter| Some(adapter.clone()))
                .collect(),
        };
        Self {
            plan,
            is_through_memory,
            device: device.clone(),
            places,
        }
    }

    fn find_encoder(&self, codec: Codec) -> Result<(Option<&Adapter>, Candidate)> {
        let mut places = self.places.iter().map(Option::as_ref);
        places
            .find_map(|place| Some((place, candidate(place, codec)?)))
            .ok_or_else(|| MF_E_TOPO_CODEC_NOT_FOUND.into())
    }
}

pub(super) fn work(
    job: &Job,
    outlet: &Arc<Outlet>,
    own: Sender<Message>,
    messages: Receiver<Message>,
    stages: &Sender<Stage>,
) {
    let is_hardware = job.plan.compression.maker != Maker::Processor;
    let _priority = is_hardware.then(Priority::for_capture);
    let (mut worker, pool) = match prepare(job, Arc::clone(outlet), own, messages) {
        Ok(parts) => parts,
        Err(error) => {
            let _ = stages.send(Stage::Ended(Err(error)));
            return;
        }
    };
    let result = worker.rehearse(&pool).and_then(|()| {
        let _ = stages.send(Stage::Ready(pool));
        worker.record()
    });
    match &result {
        Ok(()) => outlet.close(),
        Err(error) => outlet.fail(error.clone()),
    }
    let is_cut_off = result.as_ref().is_err_and(|error| error.code() == E_ABORT);
    let _ = stages.send(Stage::Ended(result));
    if is_cut_off {
        let _ = worker.come_to_rest();
    }
    if worker.is_at_rest {
        worker.release();
    } else {
        mem::forget(worker);
    }
}

fn prepare(
    job: &Job,
    outlet: Arc<Outlet>,
    own: Sender<Message>,
    messages: Receiver<Message>,
) -> Result<(Worker, Pool)> {
    let plan = &job.plan;
    let format = &plan.format;
    let (adapter, candidate) = job.find_encoder(format.codec)?;
    let device = match adapter {
        Some(adapter) if job.is_through_memory => Some(Device::new(adapter)?),
        Some(_) => Some(job.device.clone()),
        None => None,
    };
    let queue = adapter.and_then(|_| WorkQueue::for_capture());
    let readback = job
        .is_through_memory
        .then(|| Readback::new(&job.device, format))
        .transpose()?;
    let pool = Pool::new(&job.device, format, queue.clone())?;
    let transform = Transform::open(candidate.activate, plan, device.as_ref(), queue)?;
    let events = transform
        .is_async
        .then(|| transform.events().and_then(|events| listen(events, own)))
        .transpose()?;
    let frame = SECOND / i64::from(format.fps);
    let worker = Worker {
        transform,
        events,
        readback,
        messages,
        outlet,
        frame,
        key_distance: frame * i64::from(plan.key_frame_distance),
        round: Round::default(),
        is_at_rest: true,
    };
    Ok((worker, pool))
}

fn listen(events: IMFMediaEventGenerator, messages: Sender<Message>) -> Result<JoinHandle<()>> {
    let events = Movable::new(events);
    let listener = Builder::new().spawn(move || {
        let _priority = Priority::for_capture();
        let events = events.into_inner();
        loop {
            let message = match next_event(&events) {
                Ok(Some(message)) => message,
                Ok(None) => continue,
                Err(error) => {
                    let _ = messages.send(Message::Failed(error));
                    return;
                }
            };
            if messages.send(message).is_err() {
                return;
            }
        }
    })?;
    Ok(listener)
}

fn next_event(events: &IMFMediaEventGenerator) -> Result<Option<Message>> {
    let event = unsafe { events.GetEvent(MF_EVENT_FLAG_NONE) }?;
    unsafe { event.GetStatus() }?.ok()?;
    let kind = MF_EVENT_TYPE(unsafe { event.GetType() }? as i32);
    let known = [
        (METransformNeedInput, Message::InputWanted),
        (METransformHaveOutput, Message::OutputReady),
        (METransformDrainComplete, Message::Drained),
    ];
    let message = known.into_iter().find(|(known, _)| *known == kind);
    Ok(message.map(|(_, message)| message))
}

#[derive(Default)]
struct Round {
    waiting: VecDeque<Picture<Canvas>>,
    ready: VecDeque<Picture<IMFSample>>,
    wanted: usize,
    delivered: usize,
    last_key: Option<MediaTime>,
    is_rehearsal: bool,
    is_ending: bool,
    is_draining: bool,
}

struct Worker {
    transform: Transform,
    events: Option<JoinHandle<()>>,
    readback: Option<Readback>,
    messages: Receiver<Message>,
    outlet: Arc<Outlet>,
    frame: i64,
    key_distance: i64,
    round: Round,
    is_at_rest: bool,
}

impl Worker {
    fn rehearse(&mut self, pool: &Pool) -> Result<()> {
        let times = (0..).step_by(self.frame as usize).map(MediaTime);
        let pictures = times.map_while(|time| {
            pool.take().map(|content| Picture {
                content,
                time,
                is_key: false,
            })
        });
        self.round = Round {
            waiting: pictures.collect(),
            is_rehearsal: true,
            is_ending: true,
            ..Round::default()
        };
        self.run()?;
        if self.round.delivered != POOL_SIZE {
            return Err(MF_E_INVALIDREQUEST.into());
        }
        Ok(())
    }

    fn record(&mut self) -> Result<()> {
        self.round = Round::default();
        self.run()
    }

    fn run(&mut self) -> Result<()> {
        self.is_at_rest = !self.transform.is_async;
        self.transform.start()?;
        while !self.advance()? {
            match self.next_message() {
                None => {}
                Some(Message::InputWanted) => self.round.wanted += 1,
                Some(Message::OutputReady) => {
                    let packet = self.transform.read_packet()?;
                    self.deliver(packet);
                }
                Some(Message::Drained) => {
                    self.is_at_rest = true;
                    return Ok(());
                }
                Some(Message::Failed(error)) => return Err(error),
                Some(Message::Picture(picture)) => self.round.waiting.push_back(picture),
                Some(Message::Finish) => self.round.is_ending = true,
                Some(Message::Cancel) => return Err(E_ABORT.into()),
            }
        }
        Ok(())
    }

    fn come_to_rest(&mut self) -> Result<()> {
        if self.is_at_rest {
            return Ok(());
        }
        self.round.waiting.clear();
        self.round.ready.clear();
        if !self.round.is_draining {
            self.transform.drain()?;
        }
        let end = Instant::now() + REST_LIMIT;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.messages.recv_timeout(left).map_err(|_| E_ABORT)? {
                Message::Drained => {
                    self.is_at_rest = true;
                    return Ok(());
                }
                Message::Failed(error) => return Err(error),
                Message::OutputReady => drop(self.transform.read_packet()?),
                _ => {}
            }
        }
    }

    fn release(self) {
        self.transform.stop();
        drop(self.transform);
        if let Some(events) = self.events {
            let _ = events.join();
        }
    }

    fn next_message(&self) -> Option<Message> {
        if !self.is_copying() || self.round.ready.len() >= READY_SAMPLES {
            return Some(self.messages.recv().unwrap_or(Message::Cancel));
        }
        match self.messages.recv_timeout(READBACK_POLL) {
            Ok(message) => Some(message),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Message::Cancel),
        }
    }

    fn is_copying(&self) -> bool {
        self.readback.as_ref().is_some_and(Readback::is_busy)
    }

    fn advance(&mut self) -> Result<bool> {
        self.collect()?;
        while (self.round.wanted > 0 || !self.transform.is_async)
            && let Some(picture) = self.round.ready.pop_front()
        {
            self.give(&picture)?;
            self.collect()?;
        }
        let is_left = self.is_copying() || !self.round.waiting.is_empty();
        if is_left
            || !self.round.ready.is_empty()
            || !self.round.is_ending
            || self.round.is_draining
        {
            return Ok(false);
        }
        self.round.is_draining = true;
        self.transform.drain()?;
        if !self.transform.is_async {
            self.deliver_waiting()?;
        }
        Ok(!self.transform.is_async)
    }

    fn collect(&mut self) -> Result<()> {
        let Some(readback) = &mut self.readback else {
            let pictures = self.round.waiting.drain(..);
            self.round.ready.extend(pictures.map(Picture::into_sample));
            return Ok(());
        };
        readback.copy_from(&mut self.round.waiting);
        while self.round.ready.len() < READY_SAMPLES
            && let Some(picture) = readback.collect()?
        {
            self.round.ready.push_back(picture);
            readback.copy_from(&mut self.round.waiting);
        }
        Ok(())
    }

    fn give(&mut self, picture: &Picture<IMFSample>) -> Result<()> {
        unsafe {
            picture.content.SetSampleTime(picture.time.0)?;
            picture.content.SetSampleDuration(self.frame)?;
        }
        let due = self.round.last_key.map(|last| last.0 + self.key_distance);
        let is_due = is_key_due(due, picture.time, self.frame);
        if picture.is_key || is_due {
            self.transform.force_key();
            self.round.last_key = Some(picture.time);
        }
        if self.transform.is_async {
            self.round.wanted -= 1;
        }
        if !self.transform.give(&picture.content)? {
            self.deliver_waiting()?;
            if !self.transform.give(&picture.content)? {
                return Err(MF_E_NOTACCEPTING.into());
            }
        }
        if self.transform.is_async {
            return Ok(());
        }
        self.deliver_waiting()
    }

    fn deliver_waiting(&mut self) -> Result<()> {
        while let Some(packet) = self.transform.read_waiting_packet()? {
            self.deliver(Some(packet));
        }
        Ok(())
    }

    fn deliver(&mut self, packet: Option<Packet>) {
        let Some(packet) = packet else {
            return;
        };
        self.round.delivered += 1;
        if !self.round.is_rehearsal {
            self.outlet.send(packet);
        }
    }
}

fn is_key_due(due: Option<i64>, time: MediaTime, frame: i64) -> bool {
    due.is_none_or(|due| time.0 + frame / 2 >= due)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use windows::Win32::Media::MediaFoundation::IMFTransform;
    use windows_core::Interface;

    use super::super::tests::{MARK, Mark, devices, format, plan, test_turn};
    use super::*;

    #[test]
    fn key_frame_comes_in_time_even_when_pictures_were_skipped() {
        let frame = SECOND / 60;
        let due = Some(4 * SECOND + 1);
        assert!(is_key_due(None, MediaTime(0), frame));
        assert!(!is_key_due(due, MediaTime(4 * SECOND - frame), frame));
        assert!(is_key_due(due, MediaTime(4 * SECOND), frame));
        assert!(is_key_due(due, MediaTime(6 * SECOND), frame));
    }

    #[test]
    fn encoder_at_rest_is_released_after_a_failure_but_that_of_nvidia_outlives_its_late_work() {
        let _turn = test_turn();
        for device in devices() {
            let Some(maker) = device.adapter.maker else {
                continue;
            };
            let plan = plan(maker, format(Codec::H264, 640, 360));
            let job = Job::new(plan, false, &device, &[]);
            let outlet = Arc::new(Outlet::new(channel().0));
            let (own, messages) = channel();
            let (mut worker, pool) = prepare(&job, outlet, own, messages).unwrap();
            let held = pool.take();
            let error = worker.rehearse(&pool).unwrap_err();
            assert_eq!(error.code(), MF_E_INVALIDREQUEST);
            assert!(worker.is_at_rest);

            let alive = Arc::new(());
            let transform: IMFTransform = worker.transform.events().unwrap().cast().unwrap();
            let mark = Mark::of(&alive);
            unsafe { transform.GetAttributes().unwrap().SetUnknown(&MARK, &mark) }.unwrap();
            drop((transform, mark));
            worker.release();
            assert_eq!(Arc::strong_count(&alive) > 1, maker == Maker::Nvidia);
            drop(held);
        }
    }
}

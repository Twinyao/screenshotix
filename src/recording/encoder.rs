mod listing;
mod pool;
mod readback;
pub mod sound;
mod transform;
mod worker;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::Builder;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_INVALIDARG, E_UNEXPECTED, ERROR_TIMEOUT};
use windows::Win32::Media::MediaFoundation::MF_E_TOPO_CODEC_NOT_FOUND;
use windows_core::{Error, Result};

pub use self::listing::{offers, offers_file};
pub use self::pool::Canvas;

use self::pool::Pool;
use self::worker::{Job, Message, Outlet, Picture, Stage, work};
use crate::recording::gpu::{Device, adapters};
use crate::recording::media::{self, describe};
use crate::recording::packet::{Packet, VideoFormat};
use crate::recording::plan::Plan;
use crate::recording::timeline::MediaTime;
use crate::settings::video::{Compression, Maker};

const START_LIMIT: Duration = Duration::from_secs(3);
const STALL_LIMIT: Duration = Duration::from_secs(3);
const RELEASE_LIMIT: Duration = Duration::from_secs(1);

struct Failure {
    compression: Compression,
    error: Error,
}

pub struct Encoder {
    plan: Plan,
    device: Device,
    pool: Pool,
    messages: Sender<Message>,
    stages: Receiver<Stage>,
    outlet: Arc<Outlet>,
    last_free: Instant,
}

impl Encoder {
    pub fn start(plans: &[Plan], device: &Device, packets: &Sender<Packet>) -> Result<Self> {
        media::start()?;
        let adapters = adapters()?;
        let mut failures = Vec::new();
        for (plan, is_through_memory) in attempts(plans, device.adapter.maker) {
            let job = Job::new(plan, is_through_memory, device, &adapters);
            match Self::open(job, packets.clone(), START_LIMIT) {
                Ok(encoder) => return Ok(encoder),
                Err(error) => failures.push(Failure {
                    compression: plan.compression,
                    error,
                }),
            }
        }
        Err(summary(&failures))
    }

    fn open(job: Job, packets: Sender<Packet>, limit: Duration) -> Result<Self> {
        if !is_possible(&job.plan.format) {
            return Err(E_INVALIDARG.into());
        }
        let (plan, device) = (job.plan, job.device.clone());
        let outlet = Arc::new(Outlet::new(packets));
        let ((messages, inbox), (stage, stages)) = (channel(), channel());
        Builder::new().spawn({
            let (outlet, own) = (Arc::clone(&outlet), messages.clone());
            move || work(&job, &outlet, own, inbox, &stage)
        })?;
        match stages.recv_timeout(limit) {
            Ok(Stage::Ready(pool)) => Ok(Self {
                plan,
                device,
                pool,
                messages,
                stages,
                outlet,
                last_free: Instant::now(),
            }),
            Ok(Stage::Ended(result)) => Err(result.err().unwrap_or_else(Error::empty)),
            Err(silence) => {
                outlet.close();
                let _ = messages.send(Message::Cancel);
                Err(meaning_of(silence))
            }
        }
    }

    pub const fn format(&self) -> VideoFormat {
        self.plan.format
    }

    pub fn take_canvas(&mut self) -> Option<Canvas> {
        let canvas = self.pool.take();
        if canvas.is_some() {
            self.last_free = Instant::now();
        } else if self.last_free.elapsed() > STALL_LIMIT {
            self.outlet.fail(out_of_time());
        }
        canvas
    }

    pub fn submit(&self, canvas: Canvas, time: MediaTime, is_key: bool) -> Result<()> {
        unsafe { self.device.context.Flush() };
        let picture = Message::Picture(Picture {
            content: canvas,
            time,
            is_key,
        });
        if self.messages.send(picture).is_err() {
            self.outlet.fail(E_UNEXPECTED.into());
        }
        self.failure().map_or(Ok(()), Err)
    }

    pub fn failure(&self) -> Option<Error> {
        self.outlet.failure()
    }

    pub fn finish(self, limit: Duration) -> Result<()> {
        if let Some(error) = self.failure() {
            return Err(error);
        }
        let _ = self.messages.send(Message::Finish);
        let result = match self.stages.recv_timeout(limit) {
            Ok(Stage::Ended(result)) => result,
            Ok(Stage::Ready { .. }) => Err(E_UNEXPECTED.into()),
            Err(silence) => Err(meaning_of(silence)),
        };
        self.outlet.close();
        if result.is_ok() {
            let _ = self.stages.recv_timeout(RELEASE_LIMIT);
        }
        result
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.outlet.close();
        let _ = self.messages.send(Message::Cancel);
    }
}

fn attempts(plans: &[Plan], home: Option<Maker>) -> impl Iterator<Item = (Plan, bool)> {
    plans.iter().flat_map(move |plan| {
        let is_at_home = Some(plan.compression.maker) == home;
        let ways = is_at_home.then_some(false).into_iter().chain([true]);
        ways.map(|is_through_memory| (*plan, is_through_memory))
    })
}

const fn is_possible(format: &VideoFormat) -> bool {
    let VideoFormat {
        width, height, fps, ..
    } = *format;
    (width | height).is_multiple_of(2) && width > 0 && height > 0 && fps > 0
}

fn summary(failures: &[Failure]) -> Error {
    let lines: Vec<String> = failures
        .iter()
        .map(|Failure { compression, error }| {
            let Compression { codec, maker } = compression;
            format!("{maker:?} {codec:?}: {}", describe(error))
        })
        .collect();
    let code = failures
        .first()
        .map_or(MF_E_TOPO_CODEC_NOT_FOUND, |failure| failure.error.code());
    Error::new(code, lines.join("\n"))
}

fn meaning_of(silence: RecvTimeoutError) -> Error {
    match silence {
        RecvTimeoutError::Timeout => out_of_time(),
        RecvTimeoutError::Disconnected => E_UNEXPECTED.into(),
    }
}

fn out_of_time() -> Error {
    ERROR_TIMEOUT.to_hresult().into()
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use std::{mem, thread};

    use windows::Win32::Foundation::LUID;
    use windows::Win32::Media::MediaFoundation::{
        IMFAsyncCallback, IMFAsyncCallback_Impl, IMFAsyncResult,
    };
    use windows_core::{GUID, Ref, implement};

    use super::*;
    use crate::recording::timeline::{Pacer, SECOND};
    use crate::settings::video::Codec;

    const FINISH_LIMIT: Duration = Duration::from_secs(5);
    const SEQUENCE_PARAMETERS: u8 = 7;
    const PICTURE_PARAMETERS: u8 = 8;
    const KEY_PICTURE: u8 = 5;
    pub const MARK: GUID = GUID::from_u128(0x5c7e_e451);

    pub fn test_turn() -> MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn format(codec: Codec, width: u32, height: u32) -> VideoFormat {
        VideoFormat {
            codec,
            width,
            height,
            fps: 60,
        }
    }

    pub fn plan(maker: Maker, format: VideoFormat) -> Plan {
        Plan {
            compression: Compression {
                codec: format.codec,
                maker,
            },
            format,
            mean_bitrate: 8_000_000,
            peak_bitrate: 16_000_000,
            key_frame_distance: format.fps,
            quality_vs_speed: 50,
        }
    }

    pub fn devices() -> Vec<Device> {
        if !media::is_available() {
            return Vec::new();
        }
        let adapters = adapters().unwrap();
        adapters
            .iter()
            .map(|adapter| Device::new(adapter).unwrap())
            .collect()
    }

    fn makers_of(device: &Device) -> Vec<Maker> {
        [device.adapter.maker, Some(Maker::Processor)]
            .into_iter()
            .flatten()
            .collect()
    }

    fn open(device: &Device, maker: Maker, format: VideoFormat) -> (Encoder, Receiver<Packet>) {
        let (sender, packets) = channel();
        let encoder = Encoder::start(&[plan(maker, format)], device, &sender).unwrap();
        (encoder, packets)
    }

    fn free_canvas(encoder: &mut Encoder) -> Canvas {
        loop {
            if let Some(canvas) = encoder.take_canvas() {
                return canvas;
            }
            assert!(encoder.failure().is_none(), "{:?}", encoder.failure());
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn record(encoder: &mut Encoder, indexes: impl IntoIterator<Item = i64>, forced: &[i64]) {
        let pacer = Pacer::new(encoder.format().fps);
        for index in indexes {
            let canvas = free_canvas(encoder);
            let is_key = forced.contains(&index);
            encoder
                .submit(canvas, pacer.time_of(index), is_key)
                .unwrap();
        }
    }

    #[test]
    fn plans_are_followed_in_turn_first_with_textures_and_then_through_memory() {
        let picture = |codec| format(codec, 1_280, 720);
        let plans = [
            plan(Maker::Nvidia, picture(Codec::Av1)),
            plan(Maker::Amd, picture(Codec::H264)),
            plan(Maker::Processor, picture(Codec::H264)),
        ];
        let [chosen, other, last] = plans;
        assert!(attempts(&plans, Some(Maker::Nvidia)).eq([
            (chosen, false),
            (chosen, true),
            (other, true),
            (last, true)
        ]));
        assert!(attempts(&plans, None).eq(plans.map(|plan| (plan, true))));
    }

    #[test]
    fn every_picture_becomes_one_packet_with_key_frames_in_place() {
        let _turn = test_turn();
        for device in devices() {
            for maker in makers_of(&device) {
                let (mut encoder, packets) = open(&device, maker, format(Codec::H264, 1_280, 720));
                record(&mut encoder, (0..150).filter(|index| *index != 100), &[25]);
                encoder.finish(FINISH_LIMIT).unwrap();
                let packets: Vec<Packet> = packets.iter().collect();
                let pacer = Pacer::new(60);
                let wanted = (0..150).filter(|index| *index != 100);
                let times: Vec<MediaTime> = packets.iter().map(|packet| packet.time).collect();
                assert!(
                    times
                        .into_iter()
                        .eq(wanted.map(|index| pacer.time_of(index)))
                );
                let keys = packets.iter().filter(|packet| packet.is_key);
                let keys: Vec<i64> = keys.map(|packet| packet.time.0 * 60 / SECOND).collect();
                assert_eq!(keys.len(), 4, "{maker:?} {keys:?}");
                for packet in packets.iter().filter(|packet| packet.is_key) {
                    let units = packet
                        .bytes
                        .windows(4)
                        .filter(|part| part[..3] == [0, 0, 1]);
                    let kinds: Vec<u8> = units.map(|part| part[3] & 0x1F).collect();
                    let wanted = [SEQUENCE_PARAMETERS, PICTURE_PARAMETERS, KEY_PICTURE];
                    assert!(wanted.iter().all(|kind| kinds.contains(kind)), "{kinds:?}");
                }
                for (key, wanted) in keys.into_iter().zip([0, 25, 85, 145]) {
                    assert!((wanted - 1..=wanted).contains(&key), "{maker:?} {key}");
                }
            }
        }
    }

    #[test]
    fn missing_encoder_is_replaced_by_the_next_plan() {
        let _turn = test_turn();
        for device in devices() {
            let known = adapters().unwrap();
            let all = [Maker::Nvidia, Maker::Amd, Maker::Intel];
            let missing = all
                .into_iter()
                .find(|maker| known.iter().all(|adapter| adapter.maker != Some(*maker)));
            let Some(missing) = missing else {
                return;
            };
            let next = VideoFormat {
                fps: 30,
                ..format(Codec::H264, 640, 360)
            };
            let plans = [
                plan(missing, format(Codec::Av1, 1_280, 720)),
                plan(Maker::Processor, next),
            ];
            let encoder = Encoder::start(&plans, &device, &channel().0).unwrap();
            assert_eq!(encoder.format(), next);
            assert_eq!(encoder.plan.compression.maker, Maker::Processor);
            let alone = Encoder::start(&plans[..1], &device, &channel().0).err();
            assert_eq!(alone.unwrap().code(), MF_E_TOPO_CODEC_NOT_FOUND);
        }
    }

    #[test]
    fn encoder_of_the_second_adapter_of_a_maker_is_found() {
        let _turn = test_turn();
        for device in devices() {
            let Some(maker) = device.adapter.maker else {
                continue;
            };
            let mut other = device.clone();
            other.adapter.luid = LUID::default();
            let plan = plan(maker, format(Codec::H264, 640, 360));
            let adapters = [other.adapter.clone(), device.adapter.clone()];
            let job = Job::new(plan, true, &other, &adapters);
            let encoder = Encoder::open(job, channel().0, START_LIMIT).unwrap();
            assert_eq!(encoder.plan.compression.maker, maker);
        }
    }

    #[test]
    fn impossible_picture_is_an_error_that_names_every_attempt() {
        let _turn = test_turn();
        for device in devices() {
            let start = |width, height| {
                let plan = plan(Maker::Processor, format(Codec::H264, width, height));
                Encoder::start(&[plan], &device, &channel().0).err()
            };
            assert_eq!(start(201, 162).unwrap().code(), E_INVALIDARG);
            assert_eq!(start(0, 162).unwrap().code(), E_INVALIDARG);
            let message = start(2, 2).unwrap().message();
            assert!(message.contains("Processor H264"), "{message}");
            let nothing = Encoder::start(&[], &device, &channel().0).err();
            assert_eq!(nothing.unwrap().code(), MF_E_TOPO_CODEC_NOT_FOUND);
        }
    }

    #[test]
    fn picture_for_a_worker_that_has_gone_is_a_failure() {
        let _turn = test_turn();
        for device in devices() {
            let (mut encoder, _packets) =
                open(&device, Maker::Processor, format(Codec::H264, 640, 360));
            let _own = mem::replace(&mut encoder.messages, channel().0);
            let canvas = free_canvas(&mut encoder);
            assert!(encoder.submit(canvas, MediaTime(0), false).is_err());
            assert_eq!(encoder.failure().unwrap().code(), E_UNEXPECTED);
        }
    }

    #[test]
    fn left_encoder_ends_the_packets_at_once() {
        let _turn = test_turn();
        for device in devices() {
            for maker in makers_of(&device) {
                for _ in 0..10 {
                    let (mut encoder, packets) =
                        open(&device, maker, format(Codec::H264, 640, 360));
                    record(&mut encoder, 0..20, &[]);
                    drop(encoder);
                    assert!(packets.iter().count() <= 20);
                }
                let (encoder, packets) = open(&device, maker, format(Codec::H264, 640, 360));
                encoder.finish(FINISH_LIMIT).unwrap();
                assert_eq!(packets.iter().count(), 0);
            }
        }
    }

    #[test]
    fn canvas_that_was_not_used_can_be_taken_again() {
        let _turn = test_turn();
        for device in devices() {
            let (mut encoder, _packets) =
                open(&device, Maker::Processor, format(Codec::H264, 640, 360));
            for _ in 0..3 * pool::POOL_SIZE {
                drop(free_canvas(&mut encoder));
            }
            let all: Vec<Canvas> = (0..pool::POOL_SIZE)
                .map(|_| free_canvas(&mut encoder))
                .collect();
            assert!(encoder.take_canvas().is_none());
            assert!(encoder.failure().is_none());
            drop(all);
        }
    }

    #[test]
    fn encoder_that_does_not_start_in_time_is_left_and_the_next_one_works() {
        let _turn = test_turn();
        for device in devices() {
            for maker in makers_of(&device) {
                let format = format(Codec::H264, 640, 360);
                let is_through_memory = maker == Maker::Processor;
                let job = Job::new(plan(maker, format), is_through_memory, &device, &[]);
                let (sender, packets) = channel();
                let late = Encoder::open(job, sender, Duration::ZERO);
                assert_eq!(late.err().unwrap().code(), ERROR_TIMEOUT.to_hresult());
                assert_eq!(packets.iter().count(), 0);
                let (mut encoder, packets) = open(&device, maker, format);
                record(&mut encoder, 0..5, &[]);
                encoder.finish(FINISH_LIMIT).unwrap();
                assert_eq!(packets.iter().count(), 5);
            }
        }
    }

    #[test]
    fn encoder_that_keeps_every_canvas_too_long_is_a_failure() {
        let _turn = test_turn();
        for device in devices() {
            let (mut encoder, packets) =
                open(&device, Maker::Processor, format(Codec::H264, 640, 360));
            record(&mut encoder, 0..5, &[]);
            let mut held: Vec<Canvas> = (0..pool::POOL_SIZE)
                .map(|_| free_canvas(&mut encoder))
                .collect();
            encoder.last_free -= STALL_LIMIT + Duration::from_secs(1);
            assert!(encoder.take_canvas().is_none());
            let error = encoder.failure().unwrap();
            assert_eq!(error.code(), ERROR_TIMEOUT.to_hresult());
            let canvas = held.pop().unwrap();
            assert!(encoder.submit(canvas, MediaTime(SECOND), false).is_err());
            assert!(packets.iter().count() <= 5);
            assert!(encoder.finish(FINISH_LIMIT).is_err());
        }
    }

    #[implement(IMFAsyncCallback)]
    pub struct Mark {
        _alive: Arc<()>,
    }

    impl Mark {
        pub fn of(alive: &Arc<()>) -> IMFAsyncCallback {
            let _alive = Arc::clone(alive);
            Self { _alive }.into()
        }
    }

    impl IMFAsyncCallback_Impl for Mark_Impl {
        fn GetParameters(&self, _: *mut u32, _: *mut u32) -> Result<()> {
            Ok(())
        }

        fn Invoke(&self, _: Ref<IMFAsyncResult>) -> Result<()> {
            Ok(())
        }
    }

    fn is_gone(alive: &Arc<()>) -> bool {
        let end = Instant::now() + FINISH_LIMIT;
        while Arc::strong_count(alive) > 1 && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
        }
        Arc::strong_count(alive) == 1
    }

    #[test]
    fn nothing_stays_in_the_memory_of_the_adapter() {
        let _turn = test_turn();
        for device in devices() {
            for maker in makers_of(&device) {
                let device = Device::new(&device.adapter).unwrap();
                let (pictures, whole) = (Arc::new(()), Arc::new(()));
                let mark = Mark::of(&whole);
                unsafe { device.graphics.SetPrivateDataInterface(&MARK, &mark) }.unwrap();
                drop(mark);
                let (mut encoder, _packets) = open(&device, maker, format(Codec::H264, 640, 360));
                for index in 0..30 {
                    let canvas = free_canvas(&mut encoder);
                    let mark = Mark::of(&pictures);
                    unsafe { canvas.texture().SetPrivateDataInterface(&MARK, &mark) }.unwrap();
                    drop(mark);
                    let time = MediaTime(index * SECOND / 60);
                    encoder.submit(canvas, time, false).unwrap();
                }
                assert!(Arc::strong_count(&pictures) > 1);
                encoder.finish(FINISH_LIMIT).unwrap();
                unsafe {
                    device.context.ClearState();
                    device.context.Flush();
                }
                assert!(is_gone(&pictures), "{maker:?}");
                assert!(Arc::strong_count(&whole) > 1);
                drop(device);
                assert!(is_gone(&whole), "{maker:?}");
            }
        }
    }
}

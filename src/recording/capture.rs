mod compositor;
mod displays;
mod duplication;
mod minimizing;
mod pointer;
mod ring;
mod watch;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{E_ACCESSDENIED, E_UNEXPECTED};
use windows::Win32::Graphics::Direct3D11::{D3D11_BOX, ID3D11Device, ID3D11ShaderResourceView};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    DXGI_ERROR_DRIVER_INTERNAL_ERROR,
};
use windows_core::Error;

pub use self::displays::{display_of, displays};

use self::compositor::Compositor;
use self::duplication::Duplication;
use self::ring::Ring;
use crate::geometry::Bounds;
use crate::recording::compose::stage::Surface;
use crate::recording::priority::Priority;
use crate::recording::signal::Signal;
use crate::recording::timeline::{Moment, SECOND};

pub const SCREEN_LIGHT_NITS: f32 = 80.0;
const FIRST_PICTURE_LIMIT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Screen(String),
    Region(Bounds),
    Window(isize),
}

#[derive(Clone, Debug)]
pub struct Request {
    pub target: Target,
    pub fps: u32,
    pub is_cursor_shown: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Compositor,
    Duplication,
}

impl Way {
    const fn order(target: &Target, can_hide_border: bool) -> &'static [Self] {
        match target {
            Target::Window(_) => &[Self::Compositor],
            _ if can_hide_border => &[Self::Compositor, Self::Duplication],
            _ => &[Self::Duplication, Self::Compositor],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss {
    Gone,
    Changed,
    Minimized,
    Forbidden,
    Silent,
    DeviceLost,
    Broken(i32),
}

type Outcome<T> = Result<T, Loss>;

impl From<Error> for Loss {
    fn from(error: Error) -> Self {
        match error.code() {
            DXGI_ERROR_DEVICE_HUNG
            | DXGI_ERROR_DEVICE_REMOVED
            | DXGI_ERROR_DEVICE_RESET
            | DXGI_ERROR_DRIVER_INTERNAL_ERROR => Self::DeviceLost,
            E_ACCESSDENIED => Self::Forbidden,
            code => Self::Broken(code.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Same,
    New,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Stopped,
    Closed,
    Lost(Loss),
}

#[derive(Clone)]
pub struct Piece {
    pub view: ID3D11ShaderResourceView,
    pub place: Bounds,
    pub white: Option<f32>,
}

#[derive(Clone)]
pub struct Picture {
    pub number: u64,
    pub size: (u32, u32),
    pub pieces: Vec<Piece>,
}

impl Picture {
    pub fn new(size: (u32, u32), pieces: Vec<Piece>) -> Self {
        Self {
            number: next_number(),
            size,
            pieces,
        }
    }

    pub fn plain_view(&self) -> Option<&ID3D11ShaderResourceView> {
        let [piece] = self.pieces.as_slice() else {
            return None;
        };
        let (width, height) = (self.size.0 as i32, self.size.1 as i32);
        let is_whole = piece.place == Bounds::sized(0, 0, width, height);
        let is_plain = piece.white.is_none() && is_whole;
        is_plain.then_some(&piece.view)
    }
}

fn next_number() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed)
}

const fn box_of(area: &Bounds) -> D3D11_BOX {
    D3D11_BOX {
        left: area.x as u32,
        top: area.y as u32,
        front: 0,
        right: (area.x + area.width) as u32,
        bottom: (area.y + area.height) as u32,
        back: 1,
    }
}

struct Frame {
    surface: Surface,
    place: Bounds,
    white: Option<f32>,
}

impl Frame {
    fn piece(&self) -> Piece {
        Piece {
            view: self.surface.view.clone(),
            place: self.place,
            white: self.white,
        }
    }
}

struct State {
    frame: i64,
    rings: Vec<Ring<Frame>>,
    size: Option<(u32, u32)>,
    ending: Option<Ending>,
}

impl State {
    fn new(fps: u32) -> Self {
        Self {
            frame: length_of_frame(fps),
            rings: Vec::new(),
            size: None,
            ending: None,
        }
    }
}

fn length_of_frame(fps: u32) -> i64 {
    SECOND / i64::from(fps.max(1))
}

#[derive(Clone, Copy)]
struct Entry {
    time: Moment,
    place: Bounds,
    white: Option<f32>,
}

struct Job {
    device: ID3D11Device,
    request: Request,
    state: Mutex<State>,
    news: Condvar,
    stop: Signal,
}

trait Source: Sized {
    fn open(job: &Job) -> Outcome<Self>;
    fn run(&mut self, job: &Job) -> Ending;
}

impl Job {
    fn new(device: &ID3D11Device, request: &Request) -> Outcome<Self> {
        Ok(Self {
            device: device.clone(),
            request: request.clone(),
            state: Mutex::new(State::new(request.fps)),
            news: Condvar::new(),
            stop: Signal::lasting()?,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn frame(&self) -> i64 {
        self.state().frame
    }

    fn set_rate(&self, fps: u32) {
        let mut state = self.state();
        let frame = length_of_frame(fps);
        state.frame = frame;
        for ring in &mut state.rings {
            ring.set_frame(frame);
        }
    }

    fn prepare(&self, count: usize, size: Option<(u32, u32)>) {
        let mut state = self.state();
        state.rings = (0..count).map(|_| Ring::new(state.frame)).collect();
        state.size = size;
    }

    fn write(
        &self,
        index: usize,
        entry: Entry,
        format: DXGI_FORMAT,
        draw: impl FnOnce(&Surface),
    ) -> Outcome<()> {
        let Entry { time, place, white } = entry;
        let size = (place.width as u32, place.height as u32);
        let spare = self.state().rings[index].take();
        let surface = match spare.map(|frame| frame.surface) {
            Some(surface) if surface.has_room(format, size) => surface,
            _ => Surface::new(&self.device, format, size)?,
        };
        draw(&surface);
        let frame = Frame {
            surface,
            place,
            white,
        };
        self.state().rings[index].put(time, frame);
        self.news.notify_all();
        Ok(())
    }

    fn finish(&self, ending: Ending) {
        self.state().ending.get_or_insert(ending);
        self.news.notify_all();
    }

    fn work<Chosen: Source>(&self) {
        match Chosen::open(self) {
            Ok(mut source) => {
                let ending = source.run(self);
                self.finish(ending);
            }
            Err(loss) => self.finish(Ending::Lost(loss)),
        }
    }

    fn wait_for_first(&self) -> Outcome<()> {
        let is_waiting = |state: &mut State| {
            let is_shown = !state.rings.is_empty() && state.rings.iter().all(Ring::has_picture);
            state.ending.is_none() && !is_shown
        };
        let (state, limit) = self
            .news
            .wait_timeout_while(self.state(), FIRST_PICTURE_LIMIT, is_waiting)
            .unwrap_or_else(PoisonError::into_inner);
        match state.ending {
            Some(Ending::Lost(loss)) => Err(loss),
            Some(_) => Err(Loss::Gone),
            None if limit.timed_out() => Err(Loss::Silent),
            None => Ok(()),
        }
    }
}

struct Worker(Arc<Job>);

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.finish(Ending::Lost(Loss::Broken(E_UNEXPECTED.0)));
    }
}

pub struct Capture {
    job: Arc<Job>,
    picture: Picture,
}

impl Capture {
    pub fn start(device: &ID3D11Device, request: &Request) -> Outcome<Self> {
        let mut reason = None;
        for way in Way::order(&request.target, compositor::can_hide_border()) {
            let started = match way {
                Way::Compositor => Self::begin::<Compositor>(device, request),
                Way::Duplication => Self::begin::<Duplication>(device, request),
            };
            match started {
                Ok(capture) => return Ok(capture),
                Err(loss) => reason = reason.or(Some(loss)),
            }
        }
        Err(reason.unwrap_or(Loss::Gone))
    }

    fn begin<Chosen: Source>(device: &ID3D11Device, request: &Request) -> Outcome<Self> {
        let job = Arc::new(Job::new(device, request)?);
        let worker = Worker(Arc::clone(&job));
        let work = move || {
            let _priority = Priority::for_capture();
            worker.0.work::<Chosen>();
        };
        thread::Builder::new().spawn(work).map_err(Error::from)?;
        let mut capture = Self {
            job,
            picture: Picture::new((0, 0), Vec::new()),
        };
        capture.job.wait_for_first()?;
        capture.newest(Moment(i64::MAX))?;
        Ok(capture)
    }

    pub const fn picture(&self) -> &Picture {
        &self.picture
    }

    pub fn set_rate(&self, fps: u32) {
        self.job.set_rate(fps);
    }

    pub fn newest(&mut self, not_after: Moment) -> Outcome<Look> {
        let mut state = self.job.state();
        let mut is_new = false;
        for ring in &mut state.rings {
            is_new |= ring.advance(not_after);
        }
        if is_new {
            let shown = || state.rings.iter().filter_map(Ring::shown);
            self.picture.pieces.clear();
            self.picture.pieces.extend(shown().map(Frame::piece));
            let place = shown().next().map(|frame| frame.place).unwrap_or_default();
            self.picture.size = state
                .size
                .unwrap_or((place.width as u32, place.height as u32));
            self.picture.number = next_number();
            return Ok(Look::New);
        }
        if state.rings.iter().any(Ring::is_waiting) {
            return Ok(Look::Same);
        }
        match state.ending {
            None | Some(Ending::Stopped) => Ok(Look::Same),
            Some(Ending::Closed) => Ok(Look::Closed),
            Some(Ending::Lost(loss)) => Err(loss),
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.job.stop.set();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

    use super::*;
    use crate::recording::compose::testing::warp_device;
    use crate::recording::signal::{Alarm, Wake};

    const TICK: i64 = SECOND / 1_000;
    const LONGEST_WAIT: Duration = Duration::from_secs(5);
    const HANG: Duration = Duration::from_secs(3);

    fn paint(job: &Job, index: usize, time: i64, side: i32) {
        let place = Bounds::sized(index as i32 * 10, 0, side, side);
        let entry = Entry {
            time: Moment(time),
            place,
            white: None,
        };
        job.write(index, entry, DXGI_FORMAT_B8G8R8A8_UNORM, |_| {})
            .unwrap();
    }

    fn rest(job: &Job, time: i64) -> Wake {
        Alarm::new().unwrap().wait(time, &job.stop)
    }

    fn begin<Chosen: Source>() -> Outcome<Capture> {
        let request = Request {
            target: Target::Window(0),
            fps: 60,
            is_cursor_shown: false,
        };
        Capture::begin::<Chosen>(&warp_device(), &request)
    }

    fn ending_of(job: &Job) -> Option<Ending> {
        let start = Instant::now();
        while job.state().ending.is_none() && start.elapsed() < LONGEST_WAIT {
            thread::sleep(Duration::from_millis(1));
        }
        job.state().ending
    }

    #[test]
    fn border_decides_which_way_comes_first() {
        let window = Target::Window(1);
        let region = Target::Region(Bounds::sized(0, 0, 10, 10));
        let screen = Target::Screen("first".to_owned());
        for can_hide_border in [true, false] {
            let order = |target| Way::order(target, can_hide_border);
            assert_eq!(order(&window), [Way::Compositor]);
            assert_eq!(order(&region), order(&screen));
            assert_eq!(order(&region).len(), 2);
            assert_eq!(order(&region)[0] == Way::Compositor, can_hide_border);
        }
    }

    struct Closing;

    impl Source for Closing {
        fn open(job: &Job) -> Outcome<Self> {
            job.prepare(1, None);
            paint(job, 0, 5, 300);
            Ok(Self)
        }

        fn run(&mut self, job: &Job) -> Ending {
            assert_eq!(rest(job, 20 * TICK), Wake::InTime);
            paint(job, 0, 6, 200);
            Ending::Closed
        }
    }

    #[test]
    fn closed_window_leaves_its_last_picture() {
        let mut capture = begin::<Closing>().unwrap();
        assert_eq!(capture.picture().size, (300, 300));
        assert!(capture.picture().plain_view().is_some());
        let first = capture.picture().number;
        assert_eq!(ending_of(&capture.job), Some(Ending::Closed));
        assert_eq!(capture.newest(Moment(5)), Ok(Look::Same));
        assert_eq!(capture.newest(Moment(6)), Ok(Look::New));
        assert_eq!(capture.picture().size, (200, 200));
        assert!(capture.picture().number > first);
        assert_eq!(capture.newest(Moment(6)), Ok(Look::Closed));
    }

    struct Joined;

    impl Source for Joined {
        fn open(job: &Job) -> Outcome<Self> {
            job.prepare(2, Some((20, 10)));
            paint(job, 1, 5, 10);
            Ok(Self)
        }

        fn run(&mut self, job: &Job) -> Ending {
            assert_eq!(rest(job, 20 * TICK), Wake::InTime);
            paint(job, 0, 5, 10);
            assert_eq!(rest(job, 100 * SECOND), Wake::BySignal);
            Ending::Stopped
        }
    }

    #[test]
    fn start_waits_for_every_screen_and_the_drop_stops_the_capture() {
        let mut capture = begin::<Joined>().unwrap();
        assert_eq!(capture.picture().pieces.len(), 2);
        assert_eq!(capture.picture().size, (20, 10));
        assert!(capture.picture().plain_view().is_none());
        assert_eq!(capture.newest(Moment(i64::MAX)), Ok(Look::Same));
        let job = Arc::clone(&capture.job);
        assert_eq!(job.frame(), SECOND / 60);
        capture.set_rate(30);
        assert_eq!(job.frame(), SECOND / 30);
        drop(capture);
        assert_eq!(ending_of(&job), Some(Ending::Stopped));
    }

    struct Broken;

    impl Source for Broken {
        fn open(job: &Job) -> Outcome<Self> {
            job.prepare(1, None);
            paint(job, 0, 5, 10);
            Ok(Self)
        }

        fn run(&mut self, _: &Job) -> Ending {
            thread::sleep(Duration::from_millis(20));
            Ending::Lost(Loss::DeviceLost)
        }
    }

    impl Drop for Broken {
        fn drop(&mut self) {
            thread::sleep(HANG);
        }
    }

    #[test]
    fn loss_is_told_and_a_hanging_system_does_not_hold_the_stop() {
        let mut capture = begin::<Broken>().unwrap();
        let lost = Loss::DeviceLost;
        assert_eq!(ending_of(&capture.job), Some(Ending::Lost(lost)));
        assert_eq!(capture.newest(Moment(i64::MAX)), Err(lost));
        let start = Instant::now();
        drop(capture);
        assert!(start.elapsed() < HANG);
    }

    struct Faulty;

    impl Source for Faulty {
        fn open(job: &Job) -> Outcome<Self> {
            job.prepare(1, None);
            paint(job, 0, 5, 10);
            Ok(Self)
        }

        fn run(&mut self, _: &Job) -> Ending {
            panic!("fault of the test");
        }
    }

    #[test]
    fn fault_of_the_capture_thread_ends_the_recording() {
        let mut capture = begin::<Faulty>().unwrap();
        let unexpected = Loss::Broken(E_UNEXPECTED.0);
        assert_eq!(ending_of(&capture.job), Some(Ending::Lost(unexpected)));
        assert_eq!(capture.newest(Moment(i64::MAX)), Err(unexpected));
    }

    struct Refused;

    impl Source for Refused {
        fn open(_: &Job) -> Outcome<Self> {
            Err(Error::from(E_ACCESSDENIED).into())
        }

        fn run(&mut self, _: &Job) -> Ending {
            Ending::Stopped
        }
    }

    #[test]
    fn refused_start_has_a_reason() {
        assert_eq!(begin::<Refused>().map(|_| ()), Err(Loss::Forbidden));
        let lost = Error::from(DXGI_ERROR_DEVICE_REMOVED);
        assert_eq!(Loss::from(lost), Loss::DeviceLost);
    }
}

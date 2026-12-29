use std::ffi::c_void;
use std::mem;
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Foundation::Metadata::ApiInformation;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows_core::{Error, Interface, Result, factory, h};
use windows_sys::Win32::Foundation::{HWND as RawWindow, WAIT_FAILED, WAIT_OBJECT_0};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsWindow, IsWindowVisible, MSG, MsgWaitForMultipleObjects, PM_REMOVE,
    PeekMessageW, QS_ALLINPUT,
};

use super::displays::{Layout, Outputs, Tile, display_under};
use super::minimizing::{Minimizing, is_minimized};
use super::watch::{CHECK_PERIOD, Watch};
use super::{Ending, Entry, Job, Loss, Outcome, Source, Target, box_of};
use crate::geometry::Bounds;
use crate::recording::compose::stage::protected_context;
use crate::recording::signal::Signal;
use crate::recording::timeline::{MILLISECOND, Moment};

const BUFFERS: i32 = 2;
const SHORTEST_INTERVAL: i64 = MILLISECOND;

pub fn can_hide_border() -> bool {
    let session = h!("Windows.Graphics.Capture.GraphicsCaptureSession");
    ApiInformation::IsPropertyPresent(session, h!("IsBorderRequired")).unwrap_or(false)
}

pub struct Compositor {
    context: ID3D11DeviceContext,
    watch: Watch,
    arrived: Arc<Signal>,
    sessions: Vec<Session>,
}

impl Source for Compositor {
    fn open(job: &Job) -> Outcome<Self> {
        let (context, _) = protected_context(&job.device)?;
        let arrived = Arc::new(Signal::passing()?);
        let subjects: Vec<Subject>;
        let layout = match job.request.target {
            Target::Window(window) => {
                subjects = vec![Subject::Window(window)];
                None
            }
            _ => {
                let layout = Layout::now(&job.request.target)?;
                subjects = layout.tiles.iter().cloned().map(Subject::Tile).collect();
                Some(layout)
            }
        };
        job.prepare(subjects.len(), layout.as_ref().map(|layout| layout.size));
        let watch = Watch::new(layout)?;
        let sessions = subjects
            .into_iter()
            .map(|subject| {
                let mut session = Session::new(subject, job, &watch.outputs, &arrived)?;
                session.stream.start(job)?;
                Ok(session)
            })
            .collect::<Outcome<_>>()?;
        Ok(Self {
            context,
            watch,
            arrived,
            sessions,
        })
    }

    fn run(&mut self, job: &Job) -> Ending {
        let handles = [job.stop.handle(), self.arrived.handle()];
        loop {
            let event = unsafe {
                MsgWaitForMultipleObjects(
                    handles.len() as u32,
                    handles.as_ptr(),
                    0,
                    CHECK_PERIOD.as_millis() as u32,
                    QS_ALLINPUT,
                )
            };
            match event {
                WAIT_OBJECT_0 => return Ending::Stopped,
                WAIT_FAILED => return Ending::Lost(Error::from_thread().into()),
                _ => {}
            }
            pump_messages();
            let result = self.advance(job);
            if self.sessions.iter().any(Session::is_closed) {
                return match job.request.target {
                    Target::Window(_) => Ending::Closed,
                    _ => Ending::Lost(loss_of_screen(&Layout::now(&job.request.target))),
                };
            }
            if let Err(loss) = result {
                return Ending::Lost(loss);
            }
        }
    }
}

impl Compositor {
    fn advance(&mut self, job: &Job) -> Outcome<()> {
        for (index, session) in self.sessions.iter_mut().enumerate() {
            while let Some(frame) = session.stream.next_frame()? {
                session.copy(index, &frame, job, &self.context)?;
                frame.Close()?;
            }
        }
        if self.watch.check(job)? {
            for session in &mut self.sessions {
                session.adapt(&self.watch.outputs, job)?;
            }
        }
        Ok(())
    }
}

fn loss_of_screen(rest: &Outcome<Layout>) -> Loss {
    match rest {
        Ok(_) => Loss::Changed,
        Err(loss) => *loss,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Part {
    Whole { cut: Bounds, place: Bounds },
    Cropped,
    Missing,
}

enum Subject {
    Tile(Tile),
    Window(isize),
}

impl Subject {
    fn item(&self) -> Result<GraphicsCaptureItem> {
        let maker = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        unsafe {
            match self {
                Self::Tile(tile) => maker.CreateForMonitor(HMONITOR(tile.monitor as *mut c_void)),
                Self::Window(window) => maker.CreateForWindow(HWND(*window as *mut c_void)),
            }
        }
    }

    fn white(&self, outputs: &Outputs, known: Option<f32>) -> Option<f32> {
        match self {
            Self::Tile(tile) => outputs.white(tile.monitor, &tile.name, known),
            Self::Window(window) => match display_under(*window) {
                Some(display) => outputs.white(display.monitor, &display.name, known),
                None => known,
            },
        }
    }

    fn part(&self, content: Bounds, texture: &Bounds) -> Part {
        if content.is_empty() {
            return Part::Missing;
        }
        let seen = content.common_with(texture);
        match self {
            Self::Tile(tile) if tile.cut.common_with(&seen) == tile.cut => Part::Whole {
                cut: tile.cut,
                place: tile.place,
            },
            Self::Window(_) if seen == content => Part::Whole {
                cut: content,
                place: content,
            },
            Self::Tile(_) => Part::Missing,
            Self::Window(_) => Part::Cropped,
        }
    }

    fn room(&self, item: SizeInt32) -> SizeInt32 {
        let Self::Window(window) = self else {
            return item;
        };
        let bounds = display_under(*window)
            .map(|display| display.bounds)
            .unwrap_or_default();
        SizeInt32 {
            Width: item.Width.max(bounds.width),
            Height: item.Height.max(bounds.height),
        }
    }
}

struct Stream {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    arrival: i64,
    frame: i64,
}

impl Stream {
    fn new(
        item: &GraphicsCaptureItem,
        device: &IDirect3DDevice,
        format: DirectXPixelFormat,
        room: SizeInt32,
        arrived: &Arc<Signal>,
    ) -> Result<Self> {
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(device, format, BUFFERS, room)?;
        let session = pool.CreateCaptureSession(item)?;
        let arrival = pool.FrameArrived(&TypedEventHandler::new({
            let arrived = Arc::clone(arrived);
            move |_, _| {
                arrived.set();
                Ok(())
            }
        }))?;
        Ok(Self {
            pool,
            session,
            arrival,
            frame: 0,
        })
    }

    fn start(&mut self, job: &Job) -> Result<()> {
        let request = &job.request;
        let _ = self
            .session
            .SetIsCursorCaptureEnabled(request.is_cursor_shown);
        let _ = self.session.SetIsBorderRequired(false);
        self.follow_rate(job.frame());
        if matches!(request.target, Target::Window(_)) {
            let _ = self.session.SetIncludeSecondaryWindows(true);
        }
        self.session.StartCapture()
    }

    fn follow_rate(&mut self, frame: i64) {
        if mem::replace(&mut self.frame, frame) != frame {
            let interval = TimeSpan::from_ticks((frame / 2).max(SHORTEST_INTERVAL));
            let _ = self.session.SetMinUpdateInterval(interval);
        }
    }

    fn next_frame(&self) -> Result<Option<Direct3D11CaptureFrame>> {
        match self.pool.TryGetNextFrame() {
            Ok(frame) => Ok(Some(frame)),
            Err(error) if error.code().is_ok() => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.arrival);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

struct Session {
    subject: Subject,
    device: IDirect3DDevice,
    item: GraphicsCaptureItem,
    stream: Stream,
    arrived: Arc<Signal>,
    white: Option<f32>,
    minimizing: Option<Minimizing>,
    is_closed: Arc<AtomicBool>,
    closing: i64,
}

impl Session {
    fn new(subject: Subject, job: &Job, outputs: &Outputs, arrived: &Arc<Signal>) -> Outcome<Self> {
        let minimizing = match subject {
            Subject::Window(window) => Some(watched(window)?),
            Subject::Tile(_) => None,
        };
        let item = subject.item()?;
        let device = shared_device(&job.device)?;
        let white = subject.white(outputs, None);
        let room = subject.room(item.Size()?);
        let stream = Stream::new(&item, &device, pixel_format(white), room, arrived)?;
        let is_closed = Arc::new(AtomicBool::new(false));
        let closing = item.Closed(&TypedEventHandler::new({
            let (is_closed, arrived) = (Arc::clone(&is_closed), Arc::clone(arrived));
            move |_, _| {
                is_closed.store(true, Ordering::Release);
                arrived.set();
                Ok(())
            }
        }))?;
        Ok(Self {
            subject,
            device,
            item,
            stream,
            arrived: Arc::clone(arrived),
            white,
            minimizing,
            is_closed,
            closing,
        })
    }

    fn restart(&mut self, content: SizeInt32, job: &Job) -> Result<()> {
        let room = self.subject.room(content);
        let format = pixel_format(self.white);
        self.stream = Stream::new(&self.item, &self.device, format, room, &self.arrived)?;
        self.stream.start(job)
    }

    fn is_closed(&self) -> bool {
        let is_gone = match self.subject {
            Subject::Window(window) => unsafe { IsWindow(window as RawWindow) == 0 },
            Subject::Tile(_) => false,
        };
        is_gone || self.is_closed.load(Ordering::Acquire)
    }

    fn copy(
        &mut self,
        index: usize,
        frame: &Direct3D11CaptureFrame,
        job: &Job,
        context: &ID3D11DeviceContext,
    ) -> Outcome<()> {
        let size = frame.ContentSize()?;
        let content = Bounds::sized(0, 0, size.Width, size.Height);
        if let Some(minimizing) = &self.minimizing
            && !minimizing.is_true_size(&content)
        {
            return Ok(());
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }?;
        let mut details = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&raw mut details) };
        let room = Bounds::sized(0, 0, details.Width as i32, details.Height as i32);
        let (cut, place) = match self.subject.part(content, &room) {
            Part::Whole { cut, place } => (cut, place),
            Part::Cropped => return Ok(self.restart(size, job)?),
            Part::Missing => return Ok(()),
        };
        let entry = Entry {
            time: Moment(frame.SystemRelativeTime()?.ticks()),
            place,
            white: self
                .white
                .filter(|_| details.Format == DXGI_FORMAT_R16G16B16A16_FLOAT),
        };
        job.write(index, entry, details.Format, |surface| unsafe {
            let area = box_of(&cut);
            context.CopySubresourceRegion(
                &surface.texture,
                0,
                0,
                0,
                0,
                &texture,
                0,
                Some(&raw const area),
            );
            context.Flush();
        })
    }

    fn adapt(&mut self, outputs: &Outputs, job: &Job) -> Result<()> {
        if let Some(minimizing) = &self.minimizing {
            minimizing.note();
        }
        let size = self.item.Size()?;
        if size.Width == 0 {
            self.is_closed.store(true, Ordering::Release);
            return Ok(());
        }
        let white = self.subject.white(outputs, self.white);
        let is_other_format = white.is_some() != self.white.is_some();
        self.white = white;
        if is_other_format {
            return self.restart(size, job);
        }
        self.stream.follow_rate(job.frame());
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.closing);
    }
}

fn watched(window: isize) -> Outcome<Minimizing> {
    if unsafe { IsWindowVisible(window as RawWindow) } == 0 {
        return Err(Loss::Gone);
    }
    if is_minimized(window) {
        return Err(Loss::Minimized);
    }
    Ok(Minimizing::of(window))
}

pub fn pump_messages() {
    let mut message = MSG::default();
    unsafe {
        while PeekMessageW(&raw mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&raw const message);
        }
    }
}

fn shared_device(device: &ID3D11Device) -> Result<IDirect3DDevice> {
    let device: IDXGIDevice = device.cast()?;
    unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device) }?.cast()
}

const fn pixel_format(white: Option<f32>) -> DirectXPixelFormat {
    match white {
        Some(_) => DirectXPixelFormat::R16G16B16A16Float,
        None => DirectXPixelFormat::B8G8R8A8UIntNormalized,
    }
}

#[cfg(test)]
mod tests {
    use super::super::Request;
    use super::super::displays::displays;
    use super::*;
    use crate::recording::compose::testing::warp_device;
    use crate::recording::timeline::SECOND;

    const SCREEN: Bounds = Bounds::sized(0, 0, 1920, 1080);

    #[test]
    fn window_is_taken_whole_or_asks_for_more_room() {
        let window = Subject::Window(0);
        for size in [(1, 1), (400, 300), (1920, 1080)] {
            let content = Bounds::sized(0, 0, size.0, size.1);
            let whole = Part::Whole {
                cut: content,
                place: content,
            };
            assert_eq!(window.part(content, &SCREEN), whole);
        }
        for size in [(1921, 10), (10, 1081)] {
            let content = Bounds::sized(0, 0, size.0, size.1);
            assert_eq!(window.part(content, &SCREEN), Part::Cropped);
        }
        assert_eq!(window.part(Bounds::default(), &SCREEN), Part::Missing);
    }

    #[test]
    fn region_is_taken_only_from_a_screen_that_holds_all_of_it() {
        let (cut, place) = (
            Bounds::sized(1000, 500, 300, 200),
            Bounds::sized(50, 0, 300, 200),
        );
        let tile = Subject::Tile(Tile {
            name: "first".to_owned(),
            monitor: 1,
            cut,
            place,
        });
        let whole = Part::Whole { cut, place };
        assert_eq!(tile.part(SCREEN, &SCREEN), whole);
        let larger = Bounds::sized(0, 0, 2560, 1440);
        assert_eq!(tile.part(larger, &SCREEN), whole);
        let smaller = Bounds::sized(0, 0, 1280, 1024);
        assert_eq!(tile.part(smaller, &SCREEN), Part::Missing);
        assert_eq!(tile.part(larger, &smaller), Part::Missing);
    }

    #[test]
    fn running_capture_takes_over_a_new_rate() {
        let request = Request {
            target: Target::Screen(displays().remove(0).name),
            fps: 240,
            is_cursor_shown: false,
        };
        let job = Job::new(&warp_device(), &request).unwrap();
        let tile = Layout::now(&request.target).unwrap().tiles.remove(0);
        let outputs = Outputs::new().unwrap();
        let arrived = Arc::new(Signal::passing().unwrap());
        let mut session = Session::new(Subject::Tile(tile), &job, &outputs, &arrived).unwrap();
        for fps in [240, 60] {
            job.set_rate(fps);
            session.adapt(&outputs, &job).unwrap();
            assert_eq!(session.stream.frame, SECOND / i64::from(fps));
        }
    }

    #[test]
    fn region_that_keeps_a_screen_is_changed_and_not_gone() {
        let rest = Layout {
            size: (10, 10),
            tiles: Vec::new(),
        };
        assert_eq!(loss_of_screen(&Ok(rest)), Loss::Changed);
        assert_eq!(loss_of_screen(&Err(Loss::Gone)), Loss::Gone);
    }
}

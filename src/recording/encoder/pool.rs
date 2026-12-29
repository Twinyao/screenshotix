use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::{
    IMFAsyncCallback, IMFAsyncCallback_Impl, IMFAsyncResult, IMFSample, IMFTrackedSample,
    MFCreateDXGISurfaceBuffer, MFCreateTrackedSample,
};
use windows_core::{Interface, Ref, Result, implement};

use crate::recording::gpu::Device;
use crate::recording::media::Movable;
use crate::recording::packet::VideoFormat;
use crate::recording::priority::WorkQueue;

pub(super) const POOL_SIZE: usize = 8;

pub struct Canvas {
    texture: ID3D11Texture2D,
    sample: Movable<IMFSample>,
}

impl Canvas {
    pub const fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    pub(super) fn into_sample(self) -> IMFSample {
        self.sample.into_inner()
    }
}

#[implement(IMFAsyncCallback)]
struct WayHome {
    texture: ID3D11Texture2D,
    home: Sender<Canvas>,
    queue: Option<Arc<WorkQueue>>,
}

impl IMFAsyncCallback_Impl for WayHome_Impl {
    fn GetParameters(&self, flags: *mut u32, queue: *mut u32) -> Result<()> {
        let own = self.queue.as_ref().ok_or(E_NOTIMPL)?;
        unsafe {
            flags.write(0);
            queue.write(own.number());
        }
        Ok(())
    }

    fn Invoke(&self, result: Ref<IMFAsyncResult>) -> Result<()> {
        let sample: IMFSample = unsafe { result.ok()?.GetObject() }?.cast()?;
        let _ = self.home.send(Canvas {
            texture: self.texture.clone(),
            sample: Movable::new(sample),
        });
        Ok(())
    }
}

pub(super) struct Pool {
    home: Sender<Canvas>,
    free: Receiver<Canvas>,
    queue: Option<Arc<WorkQueue>>,
}

impl Pool {
    pub fn new(
        device: &Device,
        format: &VideoFormat,
        queue: Option<Arc<WorkQueue>>,
    ) -> Result<Self> {
        let (home, free) = channel();
        for _ in 0..POOL_SIZE {
            let texture = device.create_picture(format.width, format.height)?;
            let sample = Movable::new(tracked_sample(&texture, format)?);
            let _ = home.send(Canvas { texture, sample });
        }
        Ok(Self { home, free, queue })
    }

    pub fn take(&self) -> Option<Canvas> {
        let canvas = self.free.try_recv().ok()?;
        let tracked: IMFTrackedSample = canvas.sample.get().cast().ok()?;
        unsafe { tracked.SetAllocator(&self.way_home_of(&canvas), None) }.ok()?;
        Some(canvas)
    }

    fn way_home_of(&self, canvas: &Canvas) -> IMFAsyncCallback {
        WayHome {
            texture: canvas.texture.clone(),
            home: self.home.clone(),
            queue: self.queue.clone(),
        }
        .into()
    }
}

fn tracked_sample(texture: &ID3D11Texture2D, format: &VideoFormat) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
        buffer.SetCurrentLength(picture_size(format) as u32)?;
        let sample: IMFSample = MFCreateTrackedSample()?.cast()?;
        sample.AddBuffer(&buffer)?;
        Ok(sample)
    }
}

pub(super) const fn picture_size(format: &VideoFormat) -> usize {
    format.width as usize * format.height as usize * 3 / 2
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_HIGHEST,
    };

    use super::super::tests::{devices, format};
    use super::*;
    use crate::settings::video::Codec;

    const LONGEST_WAY: Duration = Duration::from_secs(5);

    #[implement(IMFAsyncCallback)]
    struct Witness {
        queue: u32,
        priorities: Sender<i32>,
    }

    impl IMFAsyncCallback_Impl for Witness_Impl {
        fn GetParameters(&self, flags: *mut u32, queue: *mut u32) -> Result<()> {
            unsafe {
                flags.write(0);
                queue.write(self.queue);
            }
            Ok(())
        }

        fn Invoke(&self, _: Ref<IMFAsyncResult>) -> Result<()> {
            let priority = unsafe { GetThreadPriority(GetCurrentThread()) };
            let _ = self.priorities.send(priority);
            Ok(())
        }
    }

    #[test]
    fn canvas_comes_home_before_other_work() {
        for device in devices() {
            let format = format(Codec::H264, 640, 360);
            let pool = Pool::new(&device, &format, WorkQueue::for_capture()).unwrap();
            let canvas = pool.free.recv().unwrap();
            let (mut flags, mut queue) = (0, 0);
            let way_home = pool.way_home_of(&canvas);
            unsafe { way_home.GetParameters(&raw mut flags, &raw mut queue) }.unwrap();
            let (priorities, seen) = channel();
            let witness: IMFAsyncCallback = Witness { queue, priorities }.into();
            let tracked: IMFTrackedSample = canvas.sample.get().cast().unwrap();
            unsafe { tracked.SetAllocator(&witness, None) }.unwrap();
            drop((tracked, canvas));
            let priority = seen.recv_timeout(LONGEST_WAY).unwrap();
            assert!(priority > THREAD_PRIORITY_HIGHEST, "{priority}");
        }
    }
}

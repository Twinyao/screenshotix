#[cfg(test)]
pub mod testing;

use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use windows::Win32::Foundation::E_UNEXPECTED;
use windows_core::Error;

use crate::recording::capture::{Capture, Look, Loss, Picture, Request, Target, display_of};
use crate::recording::compose::Composer;
use crate::recording::encoder::Encoder;
use crate::recording::gpu::{Device, adapter_of};
use crate::recording::packet::{Packet, VideoFormat};
use crate::recording::plan::{Extent, Plan};
use crate::recording::timeline::{MediaTime, Moment};
use crate::settings::video::{Compression, Video};

pub type Offers = Arc<OnceLock<Vec<Compression>>>;

pub trait Equipment: Send + 'static {
    type Viewer: Viewer;
    type Encoder: PictureEncoder;

    fn open_viewer(&mut self) -> Result<Self::Viewer, Loss>;
    fn open_encoder(
        &mut self,
        viewer: &Self::Viewer,
        packets: &Sender<Packet>,
    ) -> Result<Self::Encoder, Error>;
    fn renew(&mut self);
}

pub trait Viewer {
    fn newest(&mut self, not_after: Moment) -> Result<Look, Loss>;
    fn picture(&self) -> &Picture;
    fn set_rate(&self, fps: u32);
}

pub trait PictureEncoder {
    fn format(&self) -> VideoFormat;
    fn encode(&mut self, picture: &Picture, time: MediaTime, is_key: bool) -> Result<bool, Error>;
    fn failure(&self) -> Option<Error>;
    fn finish(self, limit: Duration) -> Result<(), Error>;
}

pub struct Machine {
    request: Request,
    video: Video,
    offers: Offers,
    device: Option<Device>,
}

impl Machine {
    pub fn new(target: Target, video: &Video, offers: Offers) -> Self {
        Self {
            request: Request {
                target,
                fps: video.rate.frames(),
                is_cursor_shown: video.is_cursor_shown,
            },
            video: video.clone(),
            offers,
            device: None,
        }
    }

    fn plans(&self, source: Extent, device: &Device) -> Vec<Plan> {
        let offers = self.offers.wait();
        Plan::attempts(source, &self.video, offers, device.adapter.maker)
    }
}

fn device_for(target: &Target) -> Result<Device, Loss> {
    let display = display_of(target).ok_or(Loss::Gone)?;
    let adapter = adapter_of(display.monitor)?;
    Ok(Device::new(&adapter)?)
}

impl Equipment for Machine {
    type Viewer = Capture;
    type Encoder = ComposingEncoder;

    fn open_viewer(&mut self) -> Result<Capture, Loss> {
        let device = match self.device.take() {
            Some(device) => device,
            None => device_for(&self.request.target)?,
        };
        let device = self.device.insert(device);
        Capture::start(&device.graphics, &self.request)
    }

    fn open_encoder(
        &mut self,
        viewer: &Capture,
        packets: &Sender<Packet>,
    ) -> Result<ComposingEncoder, Error> {
        let device = self.device.as_ref().ok_or(E_UNEXPECTED)?;
        let size = viewer.picture().size;
        let (width, height) = size;
        let plans = self.plans(Extent { width, height }, device);
        let encoder = Encoder::start(&plans, device, packets)?;
        let VideoFormat { width, height, .. } = encoder.format();
        let composer = Composer::new(&device.graphics, size, (width, height))?;
        Ok(ComposingEncoder { encoder, composer })
    }

    fn renew(&mut self) {
        self.device = None;
    }
}

impl Viewer for Capture {
    fn newest(&mut self, not_after: Moment) -> Result<Look, Loss> {
        Self::newest(self, not_after)
    }

    fn picture(&self) -> &Picture {
        Self::picture(self)
    }

    fn set_rate(&self, fps: u32) {
        Self::set_rate(self, fps);
    }
}

pub struct ComposingEncoder {
    encoder: Encoder,
    composer: Composer,
}

impl PictureEncoder for ComposingEncoder {
    fn format(&self) -> VideoFormat {
        self.encoder.format()
    }

    fn encode(&mut self, picture: &Picture, time: MediaTime, is_key: bool) -> Result<bool, Error> {
        let Some(canvas) = self.encoder.take_canvas() else {
            return Ok(false);
        };
        self.composer.compose(picture, None, canvas.texture())?;
        self.encoder.submit(canvas, time, is_key).map(|()| true)
    }

    fn failure(&self) -> Option<Error> {
        self.encoder.failure()
    }

    fn finish(self, limit: Duration) -> Result<(), Error> {
        self.encoder.finish(limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::gpu::adapters;
    use crate::settings::video::{Codec, Maker};

    #[test]
    fn encoder_of_the_card_that_shows_the_picture_comes_first() {
        let adapter = adapters().unwrap().remove(0);
        let mut device = Device::new(&adapter).unwrap();
        let makers = [Maker::Nvidia, Maker::Amd];
        let offers = makers.map(|maker| Compression {
            codec: Codec::H264,
            maker,
        });
        let machine = Machine::new(
            Target::Window(0),
            &Video::default(),
            Arc::new(OnceLock::from(offers.to_vec())),
        );
        for maker in makers {
            device.adapter.maker = Some(maker);
            let source = Extent {
                width: 1280,
                height: 720,
            };
            let plans = machine.plans(source, &device);
            assert_eq!(plans[0].compression.maker, maker);
        }
    }
}

use std::collections::VecDeque;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use std::{mem, thread};

use windows_core::Error;

use super::{Equipment, PictureEncoder, Viewer};
use crate::recording::capture::{Look, Loss, Picture};
use crate::recording::container::samples;
use crate::recording::packet::{Packet, VideoFormat};
use crate::recording::timeline::{MediaTime, Moment};
use crate::settings::video::Codec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encoded {
    pub encoder: u32,
    pub picture: u64,
    pub time: MediaTime,
    pub is_key: bool,
}

#[derive(Default)]
pub struct State {
    pub encoded: Vec<Encoded>,
    pub looks: Vec<Moment>,
    pub refusals: VecDeque<Loss>,
    pub loss: Option<Loss>,
    pub is_closed: bool,
    pub is_changing: bool,
    pub is_overloaded: bool,
    pub refusal: Option<Error>,
    pub failure: Option<Error>,
    pub delay: Duration,
    pub viewers: u32,
    pub rates: Vec<u32>,
    pub encoders: u32,
    pub renewals: u32,
}

#[derive(Clone)]
pub struct Stand {
    pub fps: u32,
    state: Arc<Mutex<State>>,
}

impl Stand {
    pub fn new(fps: u32) -> Self {
        Self {
            fps,
            state: Arc::default(),
        }
    }

    pub fn when_free(&self) -> Self {
        drop(self.state());
        self.clone()
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn blank() -> Picture {
    Picture::new((1280, 720), Vec::new())
}

impl Equipment for Stand {
    type Viewer = FakeViewer;
    type Encoder = FakeEncoder;

    fn open_viewer(&mut self) -> Result<FakeViewer, Loss> {
        let mut state = self.state();
        if let Some(loss) = state.refusals.pop_front() {
            return Err(loss);
        }
        state.viewers += 1;
        Ok(FakeViewer {
            stand: self.clone(),
            picture: blank(),
        })
    }

    fn open_encoder(
        &mut self,
        _: &FakeViewer,
        packets: &Sender<Packet>,
    ) -> Result<FakeEncoder, Error> {
        let mut state = self.state();
        if let Some(error) = state.refusal.take() {
            return Err(error);
        }
        state.encoders += 1;
        Ok(FakeEncoder {
            stand: self.clone(),
            number: state.encoders,
            packets: packets.clone(),
            is_first: true,
        })
    }

    fn renew(&mut self) {
        self.state().renewals += 1;
    }
}

pub struct FakeViewer {
    stand: Stand,
    picture: Picture,
}

impl Viewer for FakeViewer {
    fn newest(&mut self, not_after: Moment) -> Result<Look, Loss> {
        let mut state = self.stand.state();
        state.looks.push(not_after);
        if let Some(loss) = state.loss.take() {
            return Err(loss);
        }
        if state.is_closed {
            return Ok(Look::Closed);
        }
        if state.is_changing {
            self.picture = blank();
            return Ok(Look::New);
        }
        Ok(Look::Same)
    }

    fn picture(&self) -> &Picture {
        &self.picture
    }

    fn set_rate(&self, fps: u32) {
        self.stand.state().rates.push(fps);
    }
}

pub struct FakeEncoder {
    stand: Stand,
    number: u32,
    packets: Sender<Packet>,
    is_first: bool,
}

impl PictureEncoder for FakeEncoder {
    fn format(&self) -> VideoFormat {
        VideoFormat {
            codec: Codec::H264,
            width: 1280,
            height: 720,
            fps: self.stand.fps,
        }
    }

    fn encode(&mut self, picture: &Picture, time: MediaTime, is_key: bool) -> Result<bool, Error> {
        let mut state = self.stand.state();
        if state.is_overloaded {
            return Ok(false);
        }
        state.encoded.push(Encoded {
            encoder: self.number,
            picture: picture.number,
            time,
            is_key,
        });
        let index = i64::from(!(is_key || self.is_first));
        self.is_first = false;
        let _ = self.packets.send(Packet {
            time,
            ..samples::picture(Codec::H264, index, self.stand.fps)
        });
        let delay = mem::take(&mut state.delay);
        drop(state);
        thread::sleep(delay);
        Ok(true)
    }

    fn failure(&self) -> Option<Error> {
        self.stand.state().failure.take()
    }

    fn finish(self, _: Duration) -> Result<(), Error> {
        Ok(())
    }
}

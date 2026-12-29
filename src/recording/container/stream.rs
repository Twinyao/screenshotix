use std::collections::VecDeque;
use std::io;

use super::damaged;
use super::entries;
use super::index::{Entry, Index};
use super::movie::{Head, VIDEO_SCALE};
use super::nal::NalPacking;
use super::obu::ObuPacking;
use crate::recording::packet::{AudioFormat, Packet, Track, VideoFormat};
use crate::recording::timeline::{MediaTime, SECOND};
use crate::settings::video::Codec;

const AAC_FRAMES: u64 = 1024;

enum Packing {
    Nal(NalPacking),
    Obu(ObuPacking),
}

impl Packing {
    fn pack(&mut self, packet: &Packet) -> io::Result<Option<Vec<u8>>> {
        match self {
            Self::Nal(packing) => packing.pack(packet),
            Self::Obu(packing) => packing.pack(packet),
        }
    }

    fn entry(&self) -> Option<Vec<u8>> {
        match self {
            Self::Nal(packing) => packing.entry(),
            Self::Obu(packing) => packing.entry(),
        }
    }
}

struct Picture {
    format: VideoFormat,
    packing: Packing,
}

struct Sample {
    time: MediaTime,
    ticks: u64,
    is_key: bool,
    bytes: Vec<u8>,
}

pub struct Stream {
    pub track: Track,
    pub head: Option<Head>,
    pub index: Index,
    picture: Option<Picture>,
    scale: u32,
    waiting: VecDeque<Sample>,
    backlog: usize,
}

impl Stream {
    pub fn video(format: VideoFormat) -> Self {
        let packing = match format.codec {
            Codec::Av1 => Packing::Obu(ObuPacking::new(format)),
            Codec::H264 | Codec::H265 => Packing::Nal(NalPacking::new(format)),
        };
        Self {
            track: Track::Video,
            head: None,
            index: Index::default(),
            picture: Some(Picture { format, packing }),
            scale: VIDEO_SCALE,
            waiting: VecDeque::new(),
            backlog: 0,
        }
    }

    pub fn audio(format: &AudioFormat) -> Self {
        Self {
            track: Track::Audio,
            head: Some(Head {
                track: Track::Audio,
                scale: format.rate,
                width: 0,
                height: 0,
                entry: entries::sound(format),
            }),
            index: Index::default(),
            picture: None,
            scale: format.rate,
            waiting: VecDeque::new(),
            backlog: 0,
        }
    }

    pub const fn is_video(&self) -> bool {
        self.picture.is_some()
    }

    pub const fn backlog(&self) -> usize {
        self.backlog
    }

    pub fn newest(&self) -> Option<MediaTime> {
        self.waiting.back().map(|sample| sample.time)
    }

    pub fn key_after(&self, time: MediaTime) -> Option<MediaTime> {
        self.waiting
            .iter()
            .find(|sample| sample.is_key && sample.time >= time)
            .map(|sample| sample.time)
    }

    pub fn push(&mut self, packet: Packet) -> io::Result<()> {
        let (time, is_key) = (packet.time, packet.is_key);
        let Some(bytes) = self.packed(packet)? else {
            return Ok(());
        };
        let ticks = match self.waiting.back() {
            Some(last) => self.ticks_of(time).max(last.ticks + 1),
            None => 0,
        };
        self.backlog += bytes.len();
        self.waiting.push_back(Sample {
            time,
            ticks,
            is_key: self.is_video() && is_key,
            bytes,
        });
        Ok(())
    }

    fn packed(&mut self, packet: Packet) -> io::Result<Option<Vec<u8>>> {
        let Some(Picture { format, packing }) = &mut self.picture else {
            return Ok(Some(packet.bytes));
        };
        let bytes = packing.pack(&packet)?;
        if self.head.is_none() && bytes.is_some() {
            let entry = packing.entry();
            self.head = Some(Head {
                track: Track::Video,
                scale: VIDEO_SCALE,
                width: format.width,
                height: format.height,
                entry: entry.ok_or_else(|| damaged("the picture parameters cannot be read"))?,
            });
        }
        Ok(bytes)
    }

    fn ticks_of(&self, time: MediaTime) -> u64 {
        let second = i128::from(SECOND);
        let ticks = (i128::from(time.0) * i128::from(self.scale) + second / 2) / second;
        ticks.try_into().unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.index.is_empty()
    }

    pub fn has_before(&self, edge: MediaTime) -> bool {
        self.waiting.len() > 1 && self.waiting[0].time < edge
    }

    pub fn entries_before(&self, edge: MediaTime) -> Vec<Entry> {
        self.waiting
            .iter()
            .zip(self.waiting.iter().skip(1))
            .take_while(|(sample, _)| sample.time < edge)
            .map(|(sample, next)| Entry {
                duration: (next.ticks - sample.ticks) as u32,
                size: sample.bytes.len() as u32,
                is_key: sample.is_key,
            })
            .collect()
    }

    pub fn first(&self, count: usize) -> impl Iterator<Item = &[u8]> {
        self.waiting
            .iter()
            .take(count)
            .map(|sample| sample.bytes.as_slice())
    }

    pub fn accept(&mut self, offset: u64, entries: &[Entry]) -> u64 {
        self.index.add(offset, entries);
        let size: usize = self
            .waiting
            .drain(..entries.len())
            .map(|sample| sample.bytes.len())
            .sum();
        self.backlog -= size;
        size as u64
    }

    pub fn end_at(&mut self, end: MediaTime) {
        let end = self.ticks_of(end);
        while let Some(sample) = self.waiting.pop_back_if(|sample| sample.ticks >= end) {
            self.backlog -= sample.bytes.len();
        }
        let Some(last) = self.waiting.back() else {
            self.index.end_at(end);
            return;
        };
        let longest = if self.is_video() {
            end
        } else {
            last.ticks + AAC_FRAMES
        };
        let closing = Sample {
            time: MediaTime(i64::MAX),
            ticks: end.min(longest),
            is_key: false,
            bytes: Vec::new(),
        };
        self.waiting.push_back(closing);
    }
}

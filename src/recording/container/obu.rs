use std::io;

use super::damaged;
use super::entries::{Configuration, picture};
use super::numbers::{Bits, overwrite_bits, put_compact, take_compact};
use crate::recording::packet::{Packet, VideoFormat};

const SEQUENCE: u8 = 1;
const FRAME_HEADER: u8 = 3;
const FRAME: u8 = 6;
const DROPPED: [u8; 2] = [2, 15];
const HAS_EXTENSION: u8 = 4;
const HAS_SIZE: u8 = 2;
const KIND_AND_EXTENSION: u8 = 0x7C;
const FIRST_LEVEL_WITH_TIERS: u32 = 8;
const CHOSEN_BY_THE_FRAME: u32 = 2;
const VERSION: u8 = 0x81;
const EIGHT_BITS_420: u8 = 0x0C;

struct Obu<'a> {
    kind: u8,
    head: &'a [u8],
    content: &'a [u8],
}

pub struct ObuPacking {
    format: VideoFormat,
    sequence: Vec<u8>,
    corrected: Vec<u8>,
}

impl ObuPacking {
    pub const fn new(format: VideoFormat) -> Self {
        Self {
            format,
            sequence: Vec::new(),
            corrected: Vec::new(),
        }
    }

    pub fn pack(&mut self, packet: &Packet) -> io::Result<Option<Vec<u8>>> {
        let obus = split(&packet.bytes).ok_or_else(|| damaged("the picture cannot be read"))?;
        if self.sequence.is_empty() {
            if !packet.is_key {
                return Ok(None);
            }
            self.learn(&obus)
                .ok_or_else(|| damaged("the first picture has no parameters"))?;
        }
        let mut sample = Vec::with_capacity(packet.bytes.len());
        for obu in obus {
            if obu.kind == SEQUENCE {
                if obu.content != self.sequence {
                    return Err(damaged("the parameters of the picture have changed"));
                }
                put(&mut sample, obu.head, &self.corrected);
            } else if !DROPPED.contains(&obu.kind) {
                put(&mut sample, obu.head, obu.content);
            }
        }
        Ok((!sample.is_empty()).then_some(sample))
    }

    pub fn entry(&self) -> Option<Vec<u8>> {
        let sequence = Sequence::read(&self.corrected)?;
        let mut bytes = vec![
            VERSION,
            (sequence.profile << 5 | sequence.level.number) as u8,
            (sequence.level.tier << 7) as u8 | EIGHT_BITS_420,
            0,
        ];
        put(&mut bytes, &[SEQUENCE << 3], &self.corrected);
        let coded = VideoFormat {
            width: sequence.width,
            height: sequence.height,
            ..self.format
        };
        let configuration = Configuration {
            entry: *b"av01",
            kind: *b"av1C",
            bytes,
        };
        Some(picture(&coded, &configuration))
    }

    fn learn(&mut self, obus: &[Obu]) -> Option<()> {
        let header = obus.iter().find(|obu| obu.kind == SEQUENCE)?;
        let sequence = Sequence::read(header.content)?;
        let frame = obus
            .iter()
            .find(|obu| [FRAME, FRAME_HEADER].contains(&obu.kind))?;
        let size = (self.format.width, self.format.height);
        self.sequence = header.content.to_vec();
        self.corrected = self.sequence.clone();
        if sequence.size_of_key_frame(frame.content) == Some(size) {
            sequence.overwrite_size(&mut self.corrected, size);
        }
        Some(())
    }
}

fn put(bytes: &mut Vec<u8>, head: &[u8], content: &[u8]) {
    let (first, extension) = (head[0], &head[1..]);
    bytes.push(first & KIND_AND_EXTENSION | HAS_SIZE);
    bytes.extend_from_slice(extension);
    put_compact(bytes, content.len() as u32);
    bytes.extend_from_slice(content);
}

fn split(mut bytes: &[u8]) -> Option<Vec<Obu<'_>>> {
    let mut obus = Vec::new();
    while let Some(first) = bytes.first() {
        let head_length = if first & HAS_EXTENSION == 0 { 1 } else { 2 };
        let (head, mut rest) = bytes.split_at_checked(head_length)?;
        let size = if first & HAS_SIZE == 0 {
            rest.len()
        } else {
            take_compact(&mut rest)? as usize
        };
        let (content, rest) = rest.split_at_checked(size)?;
        obus.push(Obu {
            kind: first >> 3 & 0x0F,
            head,
            content,
        });
        bytes = rest;
    }
    Some(obus)
}

struct Level {
    number: u32,
    tier: u32,
    has_decoder_model: bool,
}

struct Tools {
    screen: u32,
    whole_motion: u32,
    order_bits: usize,
}

struct Sequence {
    profile: u32,
    level: Level,
    width: u32,
    height: u32,
    size_place: usize,
    width_bits: usize,
    height_bits: usize,
    frame_number_bits: usize,
    tools: Tools,
}

impl Sequence {
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(bytes);
        let profile = bits.take(3)?;
        bits.take(1)?;
        let is_reduced = bits.is_set()?;
        if is_reduced {
            return None;
        }
        let level = Level::read(&mut bits)?;
        let width_bits = bits.take(4)? as usize + 1;
        let height_bits = bits.take(4)? as usize + 1;
        let size_place = bits.position;
        let width = bits.take(width_bits)? + 1;
        let height = bits.take(height_bits)? + 1;
        let mut frame_number_bits = 0;
        if bits.is_set()? {
            frame_number_bits = (bits.take(4)? + bits.take(3)? + 3) as usize;
        }
        bits.take(3)?;
        let tools = Tools::read(&mut bits)?;
        Some(Self {
            profile,
            level,
            width,
            height,
            size_place,
            width_bits,
            height_bits,
            frame_number_bits,
            tools,
        })
    }

    fn size_of_key_frame(&self, frame: &[u8]) -> Option<(u32, u32)> {
        let mut bits = Bits::new(frame);
        let is_repeated = bits.is_set()?;
        let kind = bits.take(2)?;
        let is_shown = bits.is_set()?;
        if is_repeated || kind != 0 || !is_shown || self.level.has_decoder_model {
            return None;
        }
        bits.is_set()?;
        let screen_tools = if self.tools.screen == CHOSEN_BY_THE_FRAME {
            bits.take(1)?
        } else {
            self.tools.screen
        };
        if screen_tools > 0 && self.tools.whole_motion == CHOSEN_BY_THE_FRAME {
            bits.is_set()?;
        }
        bits.take(self.frame_number_bits)?;
        let has_own_size = bits.is_set()?;
        bits.take(self.tools.order_bits)?;
        if !has_own_size {
            return None;
        }
        Some((
            bits.take(self.width_bits)? + 1,
            bits.take(self.height_bits)? + 1,
        ))
    }

    fn overwrite_size(&self, bytes: &mut [u8], (width, height): (u32, u32)) {
        overwrite_bits(bytes, self.size_place, self.width_bits, width - 1);
        let place = self.size_place + self.width_bits;
        overwrite_bits(bytes, place, self.height_bits, height - 1);
    }
}

impl Level {
    fn read(bits: &mut Bits) -> Option<Self> {
        let delay_bits = if bits.is_set()? {
            read_timing(bits)?
        } else {
            None
        };
        let has_display_delay = bits.is_set()?;
        let further_points = bits.take(5)?;
        let first = Self::read_point(bits, delay_bits, has_display_delay)?;
        for _ in 0..further_points {
            Self::read_point(bits, delay_bits, has_display_delay)?;
        }
        Some(first)
    }

    fn read_point(
        bits: &mut Bits,
        delay_bits: Option<usize>,
        has_display_delay: bool,
    ) -> Option<Self> {
        bits.take(12)?;
        let number = bits.take(5)?;
        let has_tier = number >= FIRST_LEVEL_WITH_TIERS;
        let tier = if has_tier { bits.take(1)? } else { 0 };
        if let Some(delay_bits) = delay_bits
            && bits.is_set()?
        {
            bits.take(2 * delay_bits + 1)?;
        }
        if has_display_delay && bits.is_set()? {
            bits.take(4)?;
        }
        Some(Self {
            number,
            tier,
            has_decoder_model: delay_bits.is_some(),
        })
    }
}

fn read_timing(bits: &mut Bits) -> Option<Option<usize>> {
    bits.take(32 + 32)?;
    if bits.is_set()? {
        let mut zeros = 0;
        while !bits.is_set()? {
            zeros += 1;
        }
        bits.take(zeros)?;
    }
    if !bits.is_set()? {
        return Some(None);
    }
    let delay_bits = bits.take(5)? as usize + 1;
    bits.take(32 + 5 + 5)?;
    Some(Some(delay_bits))
}

impl Tools {
    fn read(bits: &mut Bits) -> Option<Self> {
        bits.take(4)?;
        let has_order = bits.is_set()?;
        if has_order {
            bits.take(2)?;
        }
        let screen = read_choice(bits)?;
        let whole_motion = if screen > 0 {
            read_choice(bits)?
        } else {
            CHOSEN_BY_THE_FRAME
        };
        Some(Self {
            screen,
            whole_motion,
            order_bits: if has_order {
                bits.take(3)? as usize + 1
            } else {
                0
            },
        })
    }
}

fn read_choice(bits: &mut Bits) -> Option<u32> {
    if bits.is_set()? {
        return Some(CHOSEN_BY_THE_FRAME);
    }
    bits.take(1)
}

#[cfg(test)]
mod tests {
    use super::super::samples::{KEY_AV1, SEQUENCE_AV1};
    use super::*;
    use crate::recording::packet::Track;
    use crate::recording::timeline::MediaTime;
    use crate::settings::video::Codec;

    const KEY_160_160: &[u8] = b"\x10\x00\x08\x01\x3e\x27\xc8\x08\x08\x04\x10\x41";

    fn packing(width: u32, height: u32) -> ObuPacking {
        ObuPacking::new(VideoFormat {
            codec: Codec::Av1,
            width,
            height,
            fps: 60,
        })
    }

    fn packet(obus: &[(u8, &[u8])], is_key: bool) -> Packet {
        let mut bytes = Vec::new();
        for (kind, content) in obus {
            put(&mut bytes, &[kind << 3], content);
        }
        Packet {
            track: Track::Video,
            time: MediaTime(0),
            is_key,
            bytes,
        }
    }

    fn size_in(entry: &[u8]) -> (u16, u16) {
        let number = |place: usize| u16::from_be_bytes([entry[place], entry[place + 1]]);
        (number(32), number(34))
    }

    #[test]
    fn sequence_header_of_a_real_encoder_is_understood() {
        let sequence = Sequence::read(SEQUENCE_AV1).unwrap();
        assert_eq!((sequence.width, sequence.height), (1920, 1088));
        assert_eq!((sequence.profile, sequence.level.number), (0, 9));
        assert_eq!(sequence.size_of_key_frame(KEY_160_160), Some((160, 160)));
        assert_eq!(sequence.size_of_key_frame(KEY_AV1), Some((1280, 720)));
        for length in 0..SEQUENCE_AV1.len() {
            let _ = Sequence::read(&SEQUENCE_AV1[..length]);
        }
    }

    #[test]
    fn too_large_size_in_the_header_becomes_the_true_one_everywhere() {
        let mut packing = packing(1280, 720);
        let units = [(2, &[][..]), (1, SEQUENCE_AV1), (6, KEY_AV1)];
        for _ in 0..2 {
            let sample = packing.pack(&packet(&units, true)).unwrap().unwrap();
            let obus = split(&sample).unwrap();
            assert_eq!(obus.len(), 2);
            let sequence = Sequence::read(obus[0].content).unwrap();
            assert_eq!((sequence.width, sequence.height), (1280, 720));
            assert_eq!(obus[0].content.len(), SEQUENCE_AV1.len());
            assert_eq!(obus[1].content, KEY_AV1);
        }
        let entry = packing.entry().unwrap();
        assert_eq!(size_in(&entry), (1280, 720));
        let place = entry.windows(4).position(|part| part == b"av1C").unwrap();
        assert_eq!(entry[place + 4..place + 10], [0x81, 9, 0x8C, 0, 0x0A, 15]);
        let inside = Sequence::read(&entry[place + 10..place + 25]).unwrap();
        assert_eq!((inside.width, inside.height), (1280, 720));
    }

    #[test]
    fn header_stays_when_the_frame_has_another_size() {
        let mut packing = packing(1920, 1080);
        let units = [(1, SEQUENCE_AV1), (6, KEY_AV1)];
        let sample = packing.pack(&packet(&units, true)).unwrap().unwrap();
        assert_eq!(split(&sample).unwrap()[0].content, SEQUENCE_AV1);
        assert_eq!(size_in(&packing.entry().unwrap()), (1920, 1088));
    }

    #[test]
    fn units_without_a_size_get_one_and_padding_goes() {
        let mut packing = packing(1280, 720);
        let key = [(1, SEQUENCE_AV1), (6, KEY_AV1)];
        packing.pack(&packet(&key, true)).unwrap();
        let mut picture = packet(&[(2, &[]), (15, &[1, 2])], false);
        picture.bytes.extend([6 << 3 | HAS_EXTENSION, 8, 0x30, 5]);
        assert_eq!(
            packing.pack(&picture).unwrap().unwrap(),
            [6 << 3 | HAS_EXTENSION | HAS_SIZE, 8, 2, 0x30, 5]
        );
    }

    #[test]
    fn broken_missing_or_changed_parameters_are_an_error() {
        let mut packing = packing(1280, 720);
        let picture = packet(&[(6, &[0x30])], false);
        assert_eq!(packing.pack(&picture).unwrap(), None);
        let still_picture = [0x18, 0, 0, 0];
        for units in [&[(6, KEY_AV1)][..], &[(1, &still_picture), (6, KEY_AV1)]] {
            assert!(packing.pack(&packet(units, true)).is_err());
        }
        let mut broken = picture.clone();
        broken.bytes[1] = 9;
        assert!(packing.pack(&broken).is_err());
        let key = packet(&[(1, SEQUENCE_AV1), (6, KEY_AV1)], true);
        packing.pack(&key).unwrap();
        let other = packet(&[(1, &[0; 15]), (6, KEY_AV1)], true);
        assert!(packing.pack(&other).is_err());
    }
}

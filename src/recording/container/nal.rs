use std::io;
use std::ops::Range;

use super::damaged;
use super::entries::{Configuration, picture};
use crate::recording::packet::{Packet, VideoFormat};
use crate::settings::video::Codec;

const START_CODE: [u8; 3] = [0, 0, 1];
const ESCAPE: u8 = 3;
const LENGTH_SIZE: usize = size_of::<u32>();
const HIGH_PROFILES: [u8; 4] = [100, 110, 122, 144];
const PROFILE_AND_LEVEL: Range<usize> = 3..15;
const CHROMA_420: u8 = 0xFC | 1;
const EIGHT_BITS: u8 = 0xF8;
const FOUR_BYTE_LENGTHS: u8 = 3;

type Unit = Vec<u8>;

struct Syntax {
    kind_of: fn(u8) -> u8,
    parameters: &'static [u8],
    dropped: &'static [u8],
}

const H264: Syntax = Syntax {
    kind_of: |first| first & 0x1F,
    parameters: &[7, 8],
    dropped: &[9, 12],
};

const H265: Syntax = Syntax {
    kind_of: |first| first >> 1 & 0x3F,
    parameters: &[32, 33, 34],
    dropped: &[35, 38],
};

pub struct NalPacking {
    format: VideoFormat,
    syntax: Syntax,
    parameters: Vec<Vec<Unit>>,
}

impl NalPacking {
    pub fn new(format: VideoFormat) -> Self {
        Self {
            format,
            syntax: if format.codec == Codec::H264 {
                H264
            } else {
                H265
            },
            parameters: Vec::new(),
        }
    }

    pub fn pack(&mut self, packet: &Packet) -> io::Result<Option<Vec<u8>>> {
        let units = split(&packet.bytes);
        if self.parameters.is_empty() {
            if !packet.is_key {
                return Ok(None);
            }
            self.parameters = self.collect_parameters(&units)?;
        }
        let mut sample = Vec::with_capacity(packet.bytes.len() + units.len() * LENGTH_SIZE);
        for unit in units {
            let kind = (self.syntax.kind_of)(unit[0]);
            if let Some(place) = self.place_of(kind) {
                if !self.parameters[place].iter().any(|known| known == unit) {
                    return Err(damaged("the parameters of the picture have changed"));
                }
            } else if !self.syntax.dropped.contains(&kind) {
                sample.extend((unit.len() as u32).to_be_bytes());
                sample.extend_from_slice(unit);
            }
        }
        Ok((!sample.is_empty()).then_some(sample))
    }

    pub fn entry(&self) -> Option<Vec<u8>> {
        let configuration = match self.parameters.as_slice() {
            [sequences, pictures] => h264_configuration(sequences, pictures),
            sets @ [_, sequences, _] => self.h265_configuration(sets, sequences),
            _ => None,
        };
        Some(picture(&self.format, &configuration?))
    }

    fn place_of(&self, kind: u8) -> Option<usize> {
        self.syntax
            .parameters
            .iter()
            .position(|parameter| *parameter == kind)
    }

    fn collect_parameters(&self, units: &[&[u8]]) -> io::Result<Vec<Vec<Unit>>> {
        let mut parameters = vec![Vec::new(); self.syntax.parameters.len()];
        for unit in units {
            if let Some(place) = self.place_of((self.syntax.kind_of)(unit[0]))
                && !parameters[place].iter().any(|known| known == unit)
            {
                parameters[place].push(unit.to_vec());
            }
        }
        if parameters.iter().any(Vec::is_empty) {
            return Err(damaged("the first picture has no parameters"));
        }
        Ok(parameters)
    }

    fn h265_configuration(&self, sets: &[Vec<Unit>], sequences: &[Unit]) -> Option<Configuration> {
        let sequence = without_escapes(sequences.first()?);
        let layers = sequence.get(2)?;
        let (layer_count, is_nested) = ((layers >> 1 & 7) + 1, layers & 1);
        let mut bytes = vec![1];
        bytes.extend_from_slice(sequence.get(PROFILE_AND_LEVEL)?);
        bytes.extend([0xF0, 0, 0xFC, CHROMA_420, EIGHT_BITS, EIGHT_BITS, 0, 0]);
        bytes.push(layer_count << 3 | is_nested << 2 | FOUR_BYTE_LENGTHS);
        bytes.push(sets.len() as u8);
        for (kind, set) in self.syntax.parameters.iter().zip(sets) {
            bytes.push(0x80 | kind);
            bytes.extend((set.len() as u16).to_be_bytes());
            put_units(&mut bytes, set);
        }
        Some(Configuration {
            entry: *b"hvc1",
            kind: *b"hvcC",
            bytes,
        })
    }
}

fn h264_configuration(sequences: &[Unit], pictures: &[Unit]) -> Option<Configuration> {
    let [_, profile, limits, level, ..] = *sequences.first()?.as_slice() else {
        return None;
    };
    let mut bytes = vec![1, profile, limits, level, 0xFC | FOUR_BYTE_LENGTHS];
    bytes.push(0xE0 | sequences.len() as u8);
    put_units(&mut bytes, sequences);
    bytes.push(pictures.len() as u8);
    put_units(&mut bytes, pictures);
    if HIGH_PROFILES.contains(&profile) {
        bytes.extend([CHROMA_420, EIGHT_BITS, EIGHT_BITS, 0]);
    }
    Some(Configuration {
        entry: *b"avc1",
        kind: *b"avcC",
        bytes,
    })
}

fn put_units(bytes: &mut Vec<u8>, units: &[Unit]) {
    for unit in units {
        bytes.extend((unit.len() as u16).to_be_bytes());
        bytes.extend_from_slice(unit);
    }
}

fn split(bytes: &[u8]) -> Vec<&[u8]> {
    let mut units = Vec::new();
    let mut start = next_start(bytes, 0);
    while let Some(from) = start {
        start = next_start(bytes, from);
        let end = start.map_or(bytes.len(), |next| next - START_CODE.len());
        let unit = without_last_zeros(&bytes[from..end]);
        if !unit.is_empty() {
            units.push(unit);
        }
    }
    units
}

fn next_start(bytes: &[u8], from: usize) -> Option<usize> {
    let mut end = from + START_CODE.len();
    while end <= bytes.len() {
        if bytes[end - 1] > START_CODE[2] {
            end += START_CODE.len();
        } else if bytes[end - START_CODE.len()..end] == START_CODE {
            return Some(end);
        } else {
            end += 1;
        }
    }
    None
}

fn without_last_zeros(unit: &[u8]) -> &[u8] {
    let end = unit.iter().rposition(|byte| *byte != 0);
    &unit[..end.map_or(0, |last| last + 1)]
}

fn without_escapes(unit: &[u8]) -> Vec<u8> {
    let mut zeros = 0;
    let mut plain = Vec::with_capacity(unit.len());
    for byte in unit {
        if *byte == ESCAPE && zeros == 2 {
            zeros = 0;
            continue;
        }
        zeros = if *byte == 0 { zeros + 1 } else { 0 };
        plain.push(*byte);
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::super::samples::{
        PICTURE_H264, PICTURE_H265, SEQUENCE_H264, SEQUENCE_H265, VIDEO_H265,
    };
    use super::*;
    use crate::recording::packet::Track;
    use crate::recording::timeline::MediaTime;

    fn packing(codec: Codec) -> NalPacking {
        NalPacking::new(VideoFormat {
            codec,
            width: 1920,
            height: 1080,
            fps: 60,
        })
    }

    fn packet(units: &[&[u8]], is_key: bool) -> Packet {
        let bytes = units
            .iter()
            .enumerate()
            .flat_map(|(index, unit)| {
                let start: &[u8] = if index % 2 == 0 {
                    &[0, 0, 0, 1]
                } else {
                    &START_CODE
                };
                [start, unit].concat()
            })
            .collect();
        Packet {
            track: Track::Video,
            time: MediaTime(0),
            is_key,
            bytes,
        }
    }

    fn content<'a>(entry: &'a [u8], kind: &[u8]) -> &'a [u8] {
        let place = entry.windows(4).position(|part| part == kind).unwrap();
        let size = u32::from_be_bytes(entry[place - 4..place].try_into().unwrap());
        &entry[place + 4..place - 4 + size as usize]
    }

    #[test]
    fn h264_picture_keeps_only_its_slices_behind_lengths() {
        let mut packing = packing(Codec::H264);
        let slice: &[u8] = &[0x65, 1, 0, 0, 3, 1, 9];
        let key = packet(
            &[&[9, 0xF0], SEQUENCE_H264, PICTURE_H264, &[6, 5], slice],
            true,
        );
        let sample = packing.pack(&key).unwrap().unwrap();
        assert_eq!(
            sample,
            [&[0, 0, 0, 2, 6, 5, 0, 0, 0, 7], slice].concat().as_slice()
        );
        let entry = packing.entry().unwrap();
        assert_eq!(&entry[4..8], b"avc1");
        assert_eq!(entry[32..36], [0x07, 0x80, 0x04, 0x38]);
        assert_eq!(
            content(&entry, b"avcC"),
            [
                &[1, 0x64, 0, 0x2A, 0xFF, 0xE1, 0, 13],
                SEQUENCE_H264,
                &[1, 0, 4],
                PICTURE_H264,
                &[0xFD, 0xF8, 0xF8, 0],
            ]
            .concat()
        );
        assert_eq!(content(&entry, b"colr"), b"nclx\0\x01\0\x01\0\x01\0");
    }

    #[test]
    fn h265_configuration_has_profile_and_level_without_escapes() {
        let mut packing = packing(Codec::H265);
        let key = packet(
            &[PICTURE_H265, SEQUENCE_H265, VIDEO_H265, &[0x26, 1, 7]],
            true,
        );
        let sample = packing.pack(&key).unwrap().unwrap();
        assert_eq!(sample, [0, 0, 0, 3, 0x26, 1, 7]);
        assert_eq!(
            content(&packing.entry().unwrap(), b"hvcC"),
            [
                &[1, 0x21, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 0x7B],
                [0xF0, 0, 0xFC, 0xFD, 0xF8, 0xF8, 0, 0, 0x0F, 3].as_slice(),
                &[0xA0, 0, 1, 0, 8],
                VIDEO_H265,
                &[0xA1, 0, 1, 0, 20],
                SEQUENCE_H265,
                &[0xA2, 0, 1, 0, 4],
                PICTURE_H265,
            ]
            .concat()
        );
    }

    #[test]
    fn pictures_before_the_first_key_are_left_out() {
        let mut packing = packing(Codec::H264);
        let picture = packet(&[&[0x41, 1]], false);
        assert_eq!(packing.pack(&picture).unwrap(), None);
        assert!(packing.entry().is_none());
        let key = packet(&[SEQUENCE_H264, PICTURE_H264, &[0x65, 1]], true);
        packing.pack(&key).unwrap().unwrap();
        assert_eq!(
            packing.pack(&picture).unwrap().unwrap(),
            [0, 0, 0, 2, 0x41, 1]
        );
    }

    #[test]
    fn missing_or_changed_parameters_are_an_error() {
        let mut packing = packing(Codec::H264);
        assert!(packing.pack(&packet(&[&[0x65, 1]], true)).is_err());
        assert!(packing.pack(&packet(&[], true)).is_err());
        let key = packet(&[SEQUENCE_H264, PICTURE_H264, &[0x65, 1]], true);
        packing.pack(&key).unwrap();
        packing.pack(&key).unwrap();
        let other = packet(&[&[0x67, 0x64, 0, 0x28], PICTURE_H264, &[0x65, 1]], true);
        assert!(packing.pack(&other).is_err());
    }

    #[test]
    fn units_are_split_at_any_start_code() {
        for (bytes, expected) in [
            (&[][..], vec![]),
            (&[0, 0, 1], vec![]),
            (&[5, 0, 0, 1, 7, 0, 0], vec![&[7][..]]),
            (
                &[0, 0, 1, 7, 0, 0, 0, 0, 1, 8, 0, 0, 1, 0, 0, 1, 9],
                vec![&[7], &[8], &[9]],
            ),
            (
                &[0, 0, 1, 2, 0, 1, 0, 0, 2, 1],
                vec![&[2, 0, 1, 0, 0, 2, 1]],
            ),
        ] {
            assert_eq!(split(bytes), expected);
        }
        assert_eq!(
            without_escapes(&[0, 0, 3, 3, 0, 0, 3, 0, 0, 3, 1]),
            [0, 0, 3, 0, 0, 0, 0, 1]
        );
    }
}

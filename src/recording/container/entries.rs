use super::boxes::{Boxes, Kind};
use super::numbers::put_compact;
use crate::recording::packet::{AudioFormat, VideoFormat};

const DATA_REFERENCE: [u8; 2] = [0, 1];
const PRINT_RESOLUTION: u32 = 72 << 16;
const COLOR_DEPTH: u16 = 24;
const NO_COLOR_TABLE: u16 = u16::MAX;
const BT709: [u8; 2] = [0, 1];
const LIMITED_RANGE: u8 = 0;
const SAMPLE_BITS: u16 = 16;
const STREAM_DESCRIPTOR: u8 = 3;
const DECODER_DESCRIPTOR: u8 = 4;
const DECODER_DETAILS: u8 = 5;
const SYNC_DESCRIPTOR: u8 = 6;
const MP4_SYNC: u8 = 2;
const AAC: u8 = 0x40;
const AUDIO_STREAM: u8 = 0x15;

pub struct Configuration {
    pub entry: Kind,
    pub kind: Kind,
    pub bytes: Vec<u8>,
}

pub fn picture(format: &VideoFormat, configuration: &Configuration) -> Vec<u8> {
    let mut boxes = Boxes::default();
    boxes.nest(&configuration.entry, |entry| {
        entry.put_blank(6);
        entry.put(&DATA_REFERENCE);
        entry.put_blank(16);
        entry.put(&(format.width as u16).to_be_bytes());
        entry.put(&(format.height as u16).to_be_bytes());
        entry.put_numbers(&[PRINT_RESOLUTION, PRINT_RESOLUTION, 0]);
        entry.put(&1_u16.to_be_bytes());
        entry.put_blank(32);
        entry.put(&COLOR_DEPTH.to_be_bytes());
        entry.put(&NO_COLOR_TABLE.to_be_bytes());
        entry.nest(&configuration.kind, |inner| inner.put(&configuration.bytes));
        entry.nest(b"colr", |inner| {
            inner.put(b"nclx");
            inner.put(&[BT709, BT709, BT709].concat());
            inner.put(&[LIMITED_RANGE]);
        });
    });
    boxes.into_bytes()
}

pub fn sound(format: &AudioFormat) -> Vec<u8> {
    let mut boxes = Boxes::default();
    boxes.nest(b"mp4a", |entry| {
        entry.put_blank(6);
        entry.put(&DATA_REFERENCE);
        entry.put_blank(8);
        entry.put(&format.channels.to_be_bytes());
        entry.put(&SAMPLE_BITS.to_be_bytes());
        entry.put_blank(4);
        entry.put_numbers(&[format.rate << 16]);
        entry.nest_versioned(b"esds", 0, 0, |inner| inner.put(&stream(format)));
    });
    boxes.into_bytes()
}

fn stream(format: &AudioFormat) -> Vec<u8> {
    let bitrate = format.bitrate.to_be_bytes();
    let decoder = [
        [AAC, AUDIO_STREAM, 0, 0, 0].as_slice(),
        &bitrate,
        &bitrate,
        &descriptor(DECODER_DETAILS, &format.config),
    ]
    .concat();
    let stream = [
        [0, 0, 0].as_slice(),
        &descriptor(DECODER_DESCRIPTOR, &decoder),
        &descriptor(SYNC_DESCRIPTOR, &[MP4_SYNC]),
    ]
    .concat();
    descriptor(STREAM_DESCRIPTOR, &stream)
}

fn descriptor(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut bytes = vec![tag];
    put_compact(&mut bytes, content.len() as u32);
    bytes.extend_from_slice(content);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_entry_names_the_rate_and_carries_the_decoder_details() {
        let entry = sound(&AudioFormat {
            rate: 48_000,
            channels: 2,
            bitrate: 192_000,
            config: vec![0x11, 0x90],
        });
        let expected = [
            [0, 0, 0, 75].as_slice(),
            b"mp4a",
            &[0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
            &[0, 2, 0, 16, 0, 0, 0, 0, 0xBB, 0x80, 0, 0],
            &[0, 0, 0, 39],
            b"esds",
            &[0, 0, 0, 0, 3, 25, 0, 0, 0, 4, 17, 0x40, 0x15, 0, 0, 0],
            &[0, 2, 0xEE, 0, 0, 2, 0xEE, 0, 5, 2, 0x11, 0x90, 6, 1, 2],
        ]
        .concat();
        assert_eq!(entry, expected);
    }
}

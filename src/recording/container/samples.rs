use super::Formats;
use crate::recording::packet::{AudioFormat, Packet, Track, VideoFormat};
use crate::recording::timeline::{MediaTime, Pacer, SECOND};
use crate::settings::video::Codec;

pub const RATE: u32 = 48_000;
pub const AAC_FRAMES: i64 = 1024;
pub const FPS: u32 = 10;
pub const SEQUENCE_H264: &[u8] = b"\x67\x64\x00\x2a\xac\x2b\x40\x3c\x01\x13\xf2\xe0\x2d";
pub const PICTURE_H264: &[u8] = b"\x68\xee\x3c\xb0";
pub const VIDEO_H265: &[u8] = b"\x40\x01\x0c\x01\xff\xff\x21\x60";
pub const SEQUENCE_H265: &[u8] =
    b"\x42\x01\x01\x21\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x7b\xa0\x03";
pub const PICTURE_H265: &[u8] = b"\x44\x01\xc1\xf7";
pub const SEQUENCE_AV1: &[u8] = b"\x00\x00\x00\x4e\xab\xbf\xc3\xfe\x00\x10\xcc\x80\x80\x80\x82";
pub const KEY_AV1: &[u8] = b"\x10\x00\x08\x09\xfe\xb3\xc8\x52\x08\x10\x41\x04";

pub fn formats(codec: Option<Codec>, has_sound: bool) -> Formats {
    Formats {
        video: codec.map(|codec| VideoFormat {
            codec,
            width: 1280,
            height: 720,
            fps: FPS,
        }),
        audio: has_sound.then(|| AudioFormat {
            rate: RATE,
            channels: 2,
            bitrate: 192_000,
            config: vec![0x11, 0x90],
        }),
    }
}

pub fn picture(codec: Codec, index: i64, fps: u32) -> Packet {
    let is_key = index % i64::from(fps) == 0;
    let content = vec![index as u8 | 1; 3 + index as usize % 5];
    let start: &[u8] = &[0, 0, 0, 1];
    let parts: Vec<&[u8]> = match (codec, is_key) {
        (Codec::H264, true) => {
            vec![start, SEQUENCE_H264, start, PICTURE_H264, start, b"\x65"]
        }
        (Codec::H264, false) => vec![start, b"\x09\xf0", start, b"\x41"],
        (Codec::H265, true) => vec![
            start,
            VIDEO_H265,
            start,
            SEQUENCE_H265,
            start,
            PICTURE_H265,
            start,
            b"\x26\x01",
        ],
        (Codec::H265, false) => vec![start, b"\x02\x01"],
        (Codec::Av1, true) => vec![b"\x12\x00\x0a\x0f", SEQUENCE_AV1, b"\x30", KEY_AV1],
        (Codec::Av1, false) => vec![b"\x12\x00\x30\x30"],
    };
    Packet {
        track: Track::Video,
        time: Pacer::new(fps).time_of(index),
        is_key,
        bytes: [parts.concat(), content].concat(),
    }
}

pub fn sound(index: i64) -> Packet {
    Packet {
        track: Track::Audio,
        time: MediaTime(index * AAC_FRAMES * SECOND / i64::from(RATE)),
        is_key: true,
        bytes: vec![0x21, index as u8, (index >> 8) as u8, 7],
    }
}

pub fn packets(codec: Codec, seconds: i64) -> Vec<Packet> {
    let pictures = (0..seconds * i64::from(FPS)).map(|index| picture(codec, index, FPS));
    let sounds = seconds * i64::from(RATE) / AAC_FRAMES;
    let mut packets: Vec<Packet> = pictures.chain((0..=sounds).map(sound)).collect();
    packets.sort_by_key(|packet| {
        let delay = if packet.track == Track::Audio { 3 } else { 1 };
        packet.time.0 + delay * SECOND / 20
    });
    packets
}

pub fn seconds(seconds: i64) -> MediaTime {
    MediaTime(seconds * SECOND)
}

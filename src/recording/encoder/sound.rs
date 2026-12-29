use windows::Win32::Media::MediaFoundation::{
    AACMFTEncoder, IMFMediaType, IMFSample, IMFTransform, MF_E_INVALIDMEDIATYPE,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_USER_DATA, MFAudioFormat_AAC, MFAudioFormat_PCM, MFMediaType_Audio,
    MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows_core::{GUID, Result};

use crate::recording::media::{
    self, blob, bytes_of, empty_sample, media_type, output_of, sample_filled_by,
};
use crate::recording::packet::{AudioFormat, Packet, Track};
use crate::recording::timeline::{MediaTime, SECOND};

pub const BLOCK_FRAMES: usize = 1024;
const SAMPLE_BYTES: usize = size_of::<i16>();
const CONFIG_START: usize = 12;

pub struct SoundEncoder {
    transform: IMFTransform,
    format: AudioFormat,
    packet_size: u32,
    given_frames: usize,
    packets: usize,
}

impl SoundEncoder {
    pub fn start(rate: u32, channels: u16, bitrate: u32) -> Result<Self> {
        media::start()?;
        let transform: IMFTransform =
            unsafe { CoCreateInstance(&AACMFTEncoder, None, CLSCTX_INPROC_SERVER) }?;
        let block = u32::from(channels) * SAMPLE_BYTES as u32;
        let packed = sound_type(&MFAudioFormat_AAC, rate, channels, bitrate / u8::BITS)?;
        let plain = sound_type(&MFAudioFormat_PCM, rate, channels, rate * block)?;
        let (details, packet_size) = unsafe {
            plain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block)?;
            transform.SetOutputType(0, &packed, 0)?;
            transform.SetInputType(0, &plain, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let kind = transform.GetOutputCurrentType(0)?;
            let details = blob(&kind, &MF_MT_USER_DATA)?;
            (details, transform.GetOutputStreamInfo(0)?.cbSize)
        };
        let config = details.get(CONFIG_START..).ok_or(MF_E_INVALIDMEDIATYPE)?;
        Ok(Self {
            transform,
            format: AudioFormat {
                rate,
                channels,
                bitrate,
                config: config.to_vec(),
            },
            packet_size,
            given_frames: 0,
            packets: 0,
        })
    }

    pub const fn format(&self) -> &AudioFormat {
        &self.format
    }

    pub fn encode(&mut self, samples: &[i16]) -> Result<Vec<Packet>> {
        let channels = usize::from(self.format.channels);
        let mut packets = Vec::new();
        for block in samples.chunks(BLOCK_FRAMES * channels) {
            let sample = sample_filled_by(size_of_val(block), |bytes| {
                for (place, value) in bytes
                    .as_chunks_mut::<SAMPLE_BYTES>()
                    .0
                    .iter_mut()
                    .zip(block)
                {
                    *place = value.to_le_bytes();
                }
            })?;
            let start = self.time_of(self.given_frames);
            self.given_frames += block.len() / channels;
            let end = self.time_of(self.given_frames);
            unsafe {
                sample.SetSampleTime(start.0)?;
                sample.SetSampleDuration(end.0 - start.0)?;
                self.transform.ProcessInput(0, &sample, 0)?;
            }
            self.take_waiting(&mut packets)?;
        }
        Ok(packets)
    }

    pub fn finish(mut self) -> Result<Vec<Packet>> {
        let mut packets = Vec::new();
        unsafe {
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.transform
                .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
        }
        self.take_waiting(&mut packets)?;
        Ok(packets)
    }

    fn time_of(&self, frames: usize) -> MediaTime {
        MediaTime((frames as i128 * i128::from(SECOND) / i128::from(self.format.rate)) as i64)
    }

    fn take_waiting(&mut self, packets: &mut Vec<Packet>) -> Result<()> {
        while let Some(sample) = self.take()? {
            packets.push(Packet {
                track: Track::Audio,
                time: self.time_of(self.packets * BLOCK_FRAMES),
                is_key: true,
                bytes: bytes_of(&sample)?,
            });
            self.packets += 1;
        }
        Ok(())
    }

    fn take(&self) -> Result<Option<IMFSample>> {
        let sample = empty_sample(self.packet_size)?;
        match output_of(&self.transform, 0, Some(sample)) {
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            result => result,
        }
    }
}

fn sound_type(
    subtype: &GUID,
    rate: u32,
    channels: u16,
    bytes_per_second: u32,
) -> Result<IMFMediaType> {
    let kind = media_type(&MFMediaType_Audio, subtype)?;
    let numbers = [
        (MF_MT_AUDIO_BITS_PER_SAMPLE, i16::BITS),
        (MF_MT_AUDIO_SAMPLES_PER_SECOND, rate),
        (MF_MT_AUDIO_NUM_CHANNELS, channels.into()),
        (MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second),
    ];
    for (key, value) in numbers {
        unsafe { kind.SetUINT32(&key, value) }?;
    }
    Ok(kind)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    const RATE: u32 = 48_000;
    const BITRATE: u32 = 160_000;

    fn tone(frames: usize) -> Vec<i16> {
        (0..frames)
            .flat_map(|frame| {
                let turn = frame as f64 * 440.0 / f64::from(RATE);
                [((turn * TAU).sin() * 9_000.0) as i16; 2]
            })
            .collect()
    }

    #[test]
    fn second_of_sound_becomes_whole_blocks_without_a_gap() {
        if !media::is_available() {
            return;
        }
        let mut encoder = SoundEncoder::start(RATE, 2, BITRATE).unwrap();
        let mut packets = Vec::new();
        for part in tone(RATE as usize).chunks(2 * 480) {
            packets.extend(encoder.encode(part).unwrap());
        }
        packets.extend(encoder.finish().unwrap());
        assert_eq!(packets.len(), (RATE as usize).div_ceil(BLOCK_FRAMES));
        for (index, packet) in packets.iter().enumerate() {
            let time = index as i64 * 1_024 * SECOND / i64::from(RATE);
            assert_eq!(packet.time, MediaTime(time));
            assert_eq!(packet.track, Track::Audio);
            assert!(packet.is_key && !packet.bytes.is_empty());
        }
        let size: usize = packets.iter().map(|packet| packet.bytes.len()).sum();
        assert!((15_000..25_000).contains(&size), "{size}");
    }

    #[test]
    fn config_describes_low_complexity_stereo() {
        if !media::is_available() {
            return;
        }
        let encoder = SoundEncoder::start(RATE, 2, BITRATE).unwrap();
        let format = encoder.format();
        assert_eq!((format.rate, format.channels), (RATE, 2));
        assert_eq!(format.config[..2], [0x11, 0x90]);
    }

    #[test]
    fn nothing_given_is_nothing_got_and_odd_rates_are_refused() {
        if !media::is_available() {
            return;
        }
        let mut encoder = SoundEncoder::start(RATE, 2, BITRATE).unwrap();
        assert!(encoder.encode(&[]).unwrap().is_empty());
        assert!(encoder.finish().unwrap().is_empty());
        assert!(SoundEncoder::start(12_345, 2, BITRATE).is_err());
    }
}

mod boxes;
mod entries;
mod index;
mod movie;
mod nal;
mod numbers;
mod obu;
#[cfg(test)]
mod parser;
mod recovery;
#[cfg(test)]
pub(super) mod samples;
mod stream;

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

use self::stream::Stream;
use crate::recording::packet::{AudioFormat, Packet, VideoFormat};
use crate::recording::timeline::{MediaTime, SECOND};

pub use self::recovery::recover;

const SOUND_FRAGMENT: i64 = SECOND;
const SHORTEST_FRAGMENT: i64 = SECOND / 2;
const LONGEST_FRAGMENT: i64 = 2 * SECOND;
const PATIENCE: i64 = 2 * SECOND;
const PATIENCE_FOR_THE_FIRST_PICTURE: i64 = 30 * SECOND;
const SYNC_INTERVAL: i64 = 5 * SECOND;
const LARGEST_BACKLOG: usize = 64 * 1024 * 1024;

pub trait Storage: Read + Write + Seek {
    fn cut(&mut self, length: u64) -> io::Result<()>;
    fn sync(&mut self) -> io::Result<()>;
}

impl Storage for File {
    fn cut(&mut self, length: u64) -> io::Result<()> {
        self.set_len(length)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Formats {
    pub video: Option<VideoFormat>,
    pub audio: Option<AudioFormat>,
}

pub struct Container<S> {
    storage: S,
    streams: Vec<Stream>,
    reserve: u64,
    position: u64,
    sequence: u32,
    start: MediaTime,
    synced: MediaTime,
}

impl<S: Storage> Container<S> {
    pub fn create(storage: S, formats: Formats) -> Self {
        let video = formats.video.map(Stream::video);
        let audio = formats.audio.as_ref().map(Stream::audio);
        Self {
            storage,
            streams: video.into_iter().chain(audio).collect(),
            reserve: 0,
            position: 0,
            sequence: 0,
            start: MediaTime(0),
            synced: MediaTime(0),
        }
    }

    pub fn length(&self) -> u64 {
        self.position + self.backlog() as u64
    }

    pub fn write(&mut self, packet: Packet) -> io::Result<()> {
        self.streams
            .iter_mut()
            .find(|stream| stream.track == packet.track)
            .ok_or_else(|| damaged("the recording has no such track"))?
            .push(packet)?;
        if self.position == 0 {
            if self.is_waiting_for_a_picture() {
                return Ok(());
            }
            self.begin()?;
        }
        while let Some(edge) = self.ripe_edge() {
            self.close_fragment(edge)?;
            self.start = edge;
        }
        if self.start.0 - self.synced.0 >= SYNC_INTERVAL {
            self.storage.sync()?;
            self.synced = self.start;
        }
        Ok(())
    }

    pub fn finish(mut self, end: MediaTime) -> io::Result<Option<io::Error>> {
        for stream in &mut self.streams {
            stream.end_at(end);
        }
        if self.streams.iter().all(Stream::is_empty) {
            return Err(damaged("the recording is empty"));
        }
        if self.position == 0 {
            self.begin()?;
        }
        let loss = self.close_fragment(MediaTime(i64::MAX)).err();
        let tracks: Vec<_> = self
            .streams
            .iter()
            .filter(|stream| !stream.index.is_empty())
            .filter_map(|stream| Some((stream.head.as_ref()?, &stream.index)))
            .collect();
        if tracks.is_empty()
            && let Some(error) = loss
        {
            return Err(error);
        }
        movie::seal(&mut self.storage, self.reserve, self.position, &tracks)?;
        Ok(loss)
    }

    fn is_waiting_for_a_picture(&self) -> bool {
        let is_late = |time: MediaTime| time.0 >= PATIENCE_FOR_THE_FIRST_PICTURE;
        self.streams.iter().any(|stream| stream.head.is_none())
            && !self.streams.iter().filter_map(Stream::newest).any(is_late)
    }

    fn begin(&mut self) -> io::Result<()> {
        let heads: Vec<_> = self
            .streams
            .iter()
            .filter_map(|stream| stream.head.as_ref())
            .collect();
        let file_type = movie::file_type(&heads);
        let bytes = [&file_type, &movie::reserve(), &movie::opening(&heads)]
            .map(Vec::as_slice)
            .concat();
        self.storage.seek(SeekFrom::Start(0))?;
        self.storage.write_all(&bytes)?;
        self.streams.retain(|stream| stream.head.is_some());
        self.reserve = file_type.len() as u64;
        self.position = bytes.len() as u64;
        Ok(())
    }

    fn backlog(&self) -> usize {
        self.streams.iter().map(Stream::backlog).sum()
    }

    fn is_overfull(&self) -> bool {
        self.backlog() > LARGEST_BACKLOG
    }

    fn ripe_edge(&self) -> Option<MediaTime> {
        let edge = self.edge();
        let is_reached = |time: MediaTime| time >= edge;
        let is_late = |time: MediaTime| time.0 >= edge.0 + PATIENCE;
        let mut newest = self.streams.iter().map(Stream::newest);
        let is_ripe = newest.clone().all(|time| time.is_some_and(is_reached))
            || newest.any(|time| time.is_some_and(is_late))
            || self.is_overfull() && self.streams.iter().any(|stream| stream.has_before(edge));
        is_ripe.then_some(edge)
    }

    fn edge(&self) -> MediaTime {
        let Some(video) = self.streams.iter().find(|stream| stream.is_video()) else {
            return MediaTime(self.start.0 + SOUND_FRAGMENT);
        };
        video
            .key_after(MediaTime(self.start.0 + SHORTEST_FRAGMENT))
            .unwrap_or(MediaTime(self.start.0 + LONGEST_FRAGMENT))
    }

    fn close_fragment(&mut self, edge: MediaTime) -> io::Result<()> {
        let entries: Vec<_> = self
            .streams
            .iter()
            .map(|stream| stream.entries_before(edge))
            .collect();
        let runs: Vec<_> = self
            .streams
            .iter()
            .zip(&entries)
            .filter(|(_, entries)| !entries.is_empty())
            .map(|(stream, entries)| movie::Run {
                track: stream.track,
                start: stream.index.length(),
                entries,
            })
            .collect();
        if runs.is_empty() {
            return Ok(());
        }
        let head = movie::fragment(self.sequence + 1, &runs);
        self.storage.seek(SeekFrom::Start(self.position))?;
        self.storage.write_all(&head)?;
        for (stream, entries) in self.streams.iter().zip(&entries) {
            for bytes in stream.first(entries.len()) {
                self.storage.write_all(bytes)?;
            }
        }
        self.sequence += 1;
        self.position += head.len() as u64;
        for (stream, entries) in self.streams.iter_mut().zip(&entries) {
            self.position += stream.accept(self.position, entries);
        }
        Ok(())
    }
}

fn damaged(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::parser::*;
    use super::samples::*;
    use super::*;
    use crate::recording::packet::Track;
    use crate::recording::timeline::Pacer;
    use crate::settings::video::Codec;

    struct Disk {
        file: Cursor<Vec<u8>>,
        room: usize,
        is_watched: bool,
        synced: Vec<Vec<u8>>,
    }

    impl Disk {
        fn new(bytes: &[u8]) -> Self {
            Self {
                file: Cursor::new(bytes.to_vec()),
                room: usize::MAX,
                is_watched: false,
                synced: Vec::new(),
            }
        }
    }

    impl Read for Disk {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.file.read(buffer)
        }
    }

    impl Seek for Disk {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.file.seek(position)
        }
    }

    impl Write for Disk {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            let left = self.room.saturating_sub(self.file.position() as usize);
            if left == 0 && !buffer.is_empty() {
                return Err(io::ErrorKind::StorageFull.into());
            }
            self.file.write(&buffer[..left.min(buffer.len())])
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Storage for &mut Disk {
        fn cut(&mut self, length: u64) -> io::Result<()> {
            self.file.get_mut().truncate(length as usize);
            Ok(())
        }

        fn sync(&mut self) -> io::Result<()> {
            if self.is_watched {
                let bytes = self.file.get_ref().clone();
                self.synced.push(bytes);
            }
            Ok(())
        }
    }

    fn write_all(container: &mut Container<&mut Disk>, packets: &[Packet]) {
        for packet in packets {
            container.write(packet.clone()).unwrap();
        }
    }

    fn unfinished(formats: Formats, packets: &[Packet]) -> Vec<u8> {
        let mut disk = Disk::new(&[]);
        write_all(&mut Container::create(&mut disk, formats), packets);
        disk.file.into_inner()
    }

    fn recorded(formats: Formats, packets: &[Packet], end: MediaTime) -> Vec<u8> {
        let mut disk = Disk::new(&[]);
        let mut container = Container::create(&mut disk, formats);
        write_all(&mut container, packets);
        assert!(container.finish(end).unwrap().is_none());
        let (length, bytes) = recovered(disk.file.get_ref()).unwrap();
        assert!((length.0 - end.0).abs() < SECOND / 20);
        bytes
    }

    fn recovered(bytes: &[u8]) -> io::Result<(MediaTime, Vec<u8>)> {
        let mut disk = Disk::new(bytes);
        let time = recover(&mut disk)?;
        Ok((time, disk.file.into_inner()))
    }

    fn reserve_of(bytes: &[u8]) -> usize {
        number(bytes, 0) as usize
    }

    fn before_the_last_step(sealed: &[u8]) -> Vec<u8> {
        let place = reserve_of(sealed);
        let mut bytes = sealed.to_vec();
        bytes[place..place + 16].copy_from_slice(&movie::reserve());
        bytes
    }

    fn fragment_ends(bytes: &[u8]) -> Vec<usize> {
        atoms(bytes)
            .iter()
            .filter(|(name, ..)| name == "mdat")
            .map(|(_, place, content)| place + 8 + content.len())
            .collect()
    }

    fn assert_holds(bytes: &[u8], fragments: &[u8]) {
        let place = reserve_of(fragments) + 16;
        assert_eq!(bytes[place..fragments.len()], fragments[place..]);
        for track in finished(bytes) {
            assert_eq!(track.samples, growing(fragments)[track.number as usize - 1]);
        }
    }

    #[test]
    fn finished_file_is_ordinary_and_has_every_packet_at_its_time() {
        for codec in [Codec::H264, Codec::H265, Codec::Av1] {
            let packets = packets(codec, 5);
            let bytes = recorded(formats(Some(codec), true), &packets, seconds(5));
            let found = finished(&bytes);
            let [video, audio] = &found[..] else {
                panic!("two tracks are expected");
            };
            assert_eq!((video.number, video.scale), (1, 90_000));
            assert_eq!((audio.number, audio.scale), (2, RATE));
            assert_eq!(video.samples.len(), 50);
            assert_eq!((video.duration, audio.duration), (450_000, 240_000));
            for (index, sample) in (0..).zip(&video.samples) {
                assert_eq!((sample.start, sample.duration), (index * 9000, 9000));
                assert_eq!(sample.is_key, index % 10 == 0);
            }
            for (index, content) in (0..).zip(contents(&bytes, &video.samples)) {
                let packet = picture(codec, index, FPS).bytes;
                assert!(content.ends_with(&packet[packet.len() - 4..]));
            }
            assert_eq!(audio.samples.len(), 235);
            assert_eq!(audio.samples[234].duration, 240_000 - 234 * 1024);
            for (index, content) in (0..).zip(contents(&bytes, &audio.samples)) {
                assert_eq!(content, sound(index).bytes);
                assert_eq!(audio.samples[index as usize].start, index as u64 * 1024);
            }
        }
    }

    #[test]
    fn order_of_the_tracks_does_not_change_the_samples() {
        let packets = packets(Codec::H264, 6);
        let whole = finished(&recorded(
            formats(Some(Codec::H264), true),
            &packets,
            seconds(6),
        ));
        for first in [Track::Video, Track::Audio] {
            let mut sorted = packets.clone();
            sorted.sort_by_key(|packet| packet.track != first);
            let bytes = recorded(formats(Some(Codec::H264), true), &sorted, seconds(6));
            for (track, expected) in finished(&bytes).iter().zip(&whole) {
                assert_eq!(track.duration, expected.duration);
                let times = |found: &Found| -> Vec<_> {
                    let samples = found.samples.iter();
                    samples
                        .map(|sample| (sample.start, sample.size, sample.is_key))
                        .collect()
                };
                assert_eq!(times(track), times(expected));
            }
        }
    }

    #[test]
    fn fragments_begin_with_a_key_picture_about_every_second() {
        let bytes = unfinished(formats(Some(Codec::H264), true), &packets(Codec::H264, 5));
        let boxes = names(&bytes);
        assert_eq!(boxes[..3], ["ftyp", "free", "moov"]);
        assert_eq!(boxes[3..], ["moof", "mdat"].repeat(4));
        let [video, audio] = &growing(&bytes)[..] else {
            panic!("two tracks are expected");
        };
        assert_eq!(video.len(), 40);
        assert!(video[30].is_key && video[30].start == 270_000);
        assert_eq!(audio.last().unwrap().start / 1024, 187);
    }

    #[test]
    fn file_cut_at_any_byte_keeps_every_whole_fragment() {
        for codec in [Codec::H264, Codec::H265, Codec::Av1] {
            let packets = packets(codec, 4);
            let formats = formats(Some(codec), true);
            let sealed = recorded(formats, &packets, seconds(4));
            let between = before_the_last_step(&sealed);
            let ends = fragment_ends(&between);
            assert_eq!(ends.len(), 4);
            for source in [&between, &sealed] {
                for length in 0..source.len() {
                    let end = ends.iter().rfind(|end| **end <= length);
                    let result = recovered(&source[..length]);
                    assert_eq!(result.is_ok(), end.is_some(), "{length}");
                    if let (Ok((time, bytes)), Some(end)) = (result, end) {
                        assert_holds(&bytes, &between[..*end]);
                        let index = ends.iter().position(|known| known == end).unwrap();
                        let distance = time.0 - (index as i64 + 1) * SECOND;
                        assert!(distance.abs() < SECOND / 10);
                    }
                }
                let (time, bytes) = recovered(source).unwrap();
                assert_eq!(time, seconds(4));
                assert_eq!(bytes, sealed);
            }
        }
    }

    #[test]
    fn interrupted_recovery_can_be_repeated() {
        let packets = packets(Codec::H264, 4);
        let sealed = recorded(formats(Some(Codec::H264), true), &packets, seconds(4));
        let ends = fragment_ends(&before_the_last_step(&sealed));
        for length in [ends[1] + 100, ends[3], sealed.len() - 1] {
            let mut disk = Disk::new(&sealed[..length]);
            disk.is_watched = true;
            let time = recover(&mut disk).unwrap();
            let [first_step, last_step] = &disk.synced[..] else {
                panic!("the file is flushed twice");
            };
            assert_eq!(recovered(first_step).unwrap().1, *last_step);
            assert_eq!(recovered(last_step).unwrap().1, *last_step);
            assert!(time.0 > 0);
        }
    }

    #[test]
    fn file_that_cannot_be_recovered_is_not_changed() {
        let bytes = unfinished(formats(Some(Codec::H264), true), &packets(Codec::H264, 3));
        let opening = atoms(&bytes)[3].1;
        for source in [&bytes[..opening + 50], &bytes[..20], &[0; 500], b"text"] {
            let mut disk = Disk::new(source);
            assert!(recover(&mut disk).is_err());
            assert_eq!(disk.file.into_inner(), source);
        }
    }

    #[test]
    fn blank_pages_after_a_power_loss_are_cut_off() {
        let mut packets = packets(Codec::H264, 4);
        for packet in &mut packets {
            packet.bytes.resize(3000, 5);
        }
        let whole = unfinished(formats(Some(Codec::H264), true), &packets);
        let ends = fragment_ends(&whole);
        for page in (ends[1].next_multiple_of(4096)..ends[2] - 64).step_by(4096) {
            for length in [page, ends[2], ends[2] + 6000] {
                let mut bytes = whole[..page].to_vec();
                bytes.resize(length, 0);
                assert_holds(&recovered(&bytes).unwrap().1, &whole[..ends[1]]);
            }
        }
    }

    #[test]
    fn silence_of_zeros_does_not_look_like_a_damaged_file() {
        let sounds: Vec<Packet> = (0..240)
            .map(|index| Packet {
                bytes: vec![0; 500],
                ..sound(index)
            })
            .collect();
        let whole = unfinished(formats(None, true), &sounds);
        let ends = fragment_ends(&whole);
        assert_eq!(ends.len(), 5);
        assert_holds(&recovered(&whole).unwrap().1, &whole[..ends[3]]);
        let sealed = recorded(formats(None, true), &sounds, seconds(5));
        let between = before_the_last_step(&sealed);
        assert_holds(&recovered(&between).unwrap().1, &between[..ends[4]]);
    }

    #[test]
    fn remains_of_another_recording_are_cut_off() {
        let whole = unfinished(formats(Some(Codec::H264), true), &packets(Codec::H264, 4));
        let ends = fragment_ends(&whole);
        for tail in [
            &whole[ends[0]..ends[1]],
            &whole[ends[1] + 1..],
            &whole[..],
            b"\0\0\0\x01moof",
        ] {
            let bytes = [&whole[..ends[1]], tail].concat();
            assert_holds(&recovered(&bytes).unwrap().1, &whole[..ends[1]]);
        }
    }

    #[test]
    fn damaged_bytes_never_lead_to_a_panic() {
        let sealed = recorded(
            formats(Some(Codec::H264), true),
            &packets(Codec::H264, 2),
            seconds(2),
        );
        for source in [before_the_last_step(&sealed), sealed] {
            for place in 0..source.len() {
                for value in [0, 1, 0x7F, 0xFF] {
                    let mut bytes = source.clone();
                    bytes[place] = value;
                    let _ = recovered(&bytes);
                }
            }
        }
    }

    #[test]
    fn index_is_on_the_disk_before_the_head_points_to_it() {
        let mut disk = Disk::new(&[]);
        disk.is_watched = true;
        let mut container = Container::create(&mut disk, formats(Some(Codec::H264), true));
        write_all(&mut container, &packets(Codec::H264, 13));
        container.finish(seconds(13)).unwrap();
        let sealed = disk.file.into_inner();
        let [.., before, after] = &disk.synced[..] else {
            panic!("the file is flushed twice at the end");
        };
        assert_eq!(*before, before_the_last_step(&sealed));
        assert_eq!(*after, sealed);
        assert_eq!(disk.synced.len(), 4);
        for bytes in &disk.synced {
            recovered(bytes).unwrap();
        }
    }

    #[test]
    fn full_disk_keeps_everything_that_was_written() {
        let mut packets = packets(Codec::H264, 4);
        for packet in &mut packets {
            packet.bytes.resize(100, 5);
        }
        let sealed = recorded(formats(Some(Codec::H264), true), &packets, seconds(4));
        let between = before_the_last_step(&sealed);
        let ends = fragment_ends(&between);
        let mut ordinary = 0;
        for room in 0..sealed.len() {
            let mut disk = Disk::new(&[]);
            disk.room = room;
            let mut container = Container::create(&mut disk, formats(Some(Codec::H264), true));
            let mut is_full = false;
            for packet in &packets {
                is_full |= container.write(packet.clone()).is_err();
            }
            let result = container.finish(seconds(4));
            assert!(is_full || room >= ends[2]);
            let Some(end) = ends.iter().rfind(|end| **end <= room) else {
                assert!(result.is_err());
                continue;
            };
            disk.room = usize::MAX;
            if let Ok(loss) = result {
                assert_eq!(loss.unwrap().kind(), io::ErrorKind::StorageFull);
                let (_, bytes) = recovered(disk.file.get_ref()).unwrap();
                assert_eq!(bytes, *disk.file.get_ref());
                ordinary += 1;
            } else {
                recover(&mut disk).unwrap();
            }
            assert_holds(disk.file.get_ref(), &between[..*end]);
        }
        assert!(ordinary > 0);
    }

    #[test]
    fn packets_at_or_after_the_end_are_left_out_even_when_already_written() {
        let packets = packets(Codec::H264, 5);
        let sound_tick = SECOND / i64::from(RATE);
        for (end, pictures, sounds, last_picture) in [
            (seconds(5), 50, 235, 9000),
            (seconds(4), 40, 188, 9000),
            (MediaTime(3 * SECOND + SECOND / 20), 31, 143, 4500),
            (MediaTime(SECOND + 3), 10, 47, 9000),
            (MediaTime(2 * sound_tick), 1, 1, 4),
        ] {
            let bytes = recorded(formats(Some(Codec::H264), true), &packets, end);
            let [video, audio] = &finished(&bytes)[..] else {
                panic!("two tracks are expected");
            };
            assert_eq!(video.samples.len(), pictures);
            assert_eq!(audio.samples.len(), sounds);
            assert_eq!(video.samples.last().unwrap().duration, last_picture);
            let length = |track: &Found| track.duration as i64 * SECOND / i64::from(track.scale);
            assert!((length(video) - end.0).abs() < SECOND / 10_000);
            assert!((length(audio) - end.0).abs() < SECOND / 10_000);
        }
        let mut disk = Disk::new(&[]);
        let mut container = Container::create(&mut disk, formats(Some(Codec::H264), true));
        write_all(&mut container, &packets);
        assert!(container.finish(MediaTime(0)).is_err());
    }

    #[test]
    fn silent_track_is_left_out_and_does_not_hold_the_file_back() {
        for silent in [Track::Video, Track::Audio] {
            let mut packets = packets(Codec::H264, 20);
            packets.retain(|packet| packet.track != silent || packet.time.0 == 0);
            let mut disk = Disk::new(&[]);
            let mut container = Container::create(&mut disk, formats(Some(Codec::H264), true));
            write_all(&mut container, &packets);
            let waiting = container.backlog();
            assert!(waiting < 5 * 200, "{waiting}");
            container.finish(seconds(20)).unwrap();
            let found = finished(disk.file.get_ref());
            assert_eq!(found.len(), 2);
            assert!(found.iter().any(|track| track.samples.len() == 1));
        }
        let mut packets = packets(Codec::H264, 5);
        packets.retain(|packet| packet.track == Track::Video);
        let bytes = recorded(formats(Some(Codec::H264), true), &packets, seconds(5));
        assert_eq!(finished(&bytes).len(), 1);
        assert_eq!(finished(&bytes)[0].samples.len(), 50);
        let bytes = unfinished(formats(Some(Codec::H264), true), &packets);
        assert_eq!(finished(&recovered(&bytes).unwrap().1).len(), 1);
    }

    #[test]
    fn sound_without_a_single_picture_is_kept() {
        let sounds: Vec<Packet> = (0..200).map(sound).collect();
        let bytes = recorded(formats(Some(Codec::H264), true), &sounds, seconds(4));
        let [audio] = &finished(&bytes)[..] else {
            panic!("only the sound is expected");
        };
        assert_eq!((audio.number, audio.samples.len()), (2, 188));
    }

    #[test]
    fn sound_is_not_held_back_for_ever_by_a_missing_picture() {
        let mut disk = Disk::new(&[]);
        let mut container = Container::create(&mut disk, formats(Some(Codec::H264), true));
        let sounds: Vec<Packet> = (0..1500).map(sound).collect();
        write_all(&mut container, &sounds);
        assert!(container.backlog() < 5 * 200);
        assert!(container.write(picture(Codec::H264, 0, FPS)).is_err());
        let (time, bytes) = recovered(disk.file.get_ref()).unwrap();
        assert!(time > seconds(30));
        let [audio] = &finished(&bytes)[..] else {
            panic!("only the sound is expected");
        };
        assert_eq!(audio.samples[1000].start, 1000 * 1024);
    }

    #[test]
    fn recording_of_sound_alone_is_finished_and_recovered() {
        let sounds: Vec<Packet> = (0..=235).map(sound).collect();
        let sealed = recorded(formats(None, true), &sounds, seconds(5));
        assert_eq!(finished(&sealed)[0].samples.len(), 235);
        let unfinished = unfinished(formats(None, true), &sounds);
        assert_eq!(fragment_ends(&unfinished).len(), 5);
        let (time, bytes) = recovered(&unfinished).unwrap();
        assert!(time > MediaTime(49 * SECOND / 10));
        assert_eq!(finished(&bytes)[0].samples.len(), 235);
    }

    #[test]
    fn skipped_pictures_and_late_starts_leave_no_hole() {
        let indexes = [3, 4, 5, 6, 20, 21, 30, 47];
        let mut packets: Vec<Packet> = indexes
            .map(|index| Packet {
                is_key: true,
                time: Pacer::new(FPS).time_of(index),
                ..picture(Codec::H264, 0, FPS)
            })
            .into();
        packets.push(packets[7].clone());
        let bytes = recorded(formats(Some(Codec::H264), false), &packets, seconds(5));
        let samples = &finished(&bytes)[0].samples;
        let starts: Vec<u64> = samples.iter().map(|sample| sample.start).collect();
        let slot = 9000;
        let expected = [0, 4, 5, 6, 20, 21, 30, 47].map(|index| index * slot);
        assert_eq!(starts[..8], expected);
        assert_eq!(starts[8], 47 * slot + 1);
        assert_eq!(samples[3].duration, 14 * slot);
        assert_eq!(finished(&bytes)[0].duration, 50 * slot);
    }

    #[test]
    fn hour_at_240_frames_has_exact_times_and_little_waiting() {
        let mut disk = Disk::new(&[]);
        let mut container = Container::create(&mut disk, formats(Some(Codec::H264), true));
        let (mut next_sound, mut most_waiting) = (0, 0);
        for index in 0..3600 * 240 {
            container.write(picture(Codec::H264, index, 240)).unwrap();
            while next_sound * AAC_FRAMES * 240 < index * i64::from(RATE) {
                container.write(sound(next_sound)).unwrap();
                next_sound += 1;
            }
            let waiting = container.backlog();
            most_waiting = waiting.max(most_waiting);
        }
        assert!(most_waiting < 8_000, "{most_waiting}");
        container.finish(seconds(3600)).unwrap();
        let [video, audio] = &finished(disk.file.get_ref())[..] else {
            panic!("two tracks are expected");
        };
        assert_eq!(video.samples.len(), 3600 * 240);
        assert_eq!(
            (video.duration, audio.duration),
            (3600 * 90_000, 3600 * u64::from(RATE))
        );
        for (index, sample) in (0..).zip(&video.samples) {
            assert_eq!(
                (sample.start, sample.is_key),
                (index * 375, index % 240 == 0)
            );
        }
        for (index, sample) in (0..).zip(&audio.samples) {
            assert_eq!(sample.start, index * 1024);
        }
    }

    #[test]
    fn time_goes_on_after_twenty_hours() {
        let mut packets = vec![picture(Codec::H264, 0, FPS)];
        packets.extend((1..7200).map(|index| Packet {
            time: seconds(index * 10),
            ..picture(Codec::H264, 1, FPS)
        }));
        let bytes = recorded(formats(Some(Codec::H264), false), &packets, seconds(72_000));
        let video = &finished(&bytes)[0];
        assert_eq!(video.duration, 72_000 * 90_000);
        assert_eq!(video.samples[7199].start, 71_990 * 90_000);
        assert_eq!(number(inside(&bytes, "moov/mvhd"), 16), 72_000_000);
        let unfinished = unfinished(formats(Some(Codec::H264), false), &packets);
        assert_eq!(recovered(&unfinished).unwrap().0, seconds(71_990));
    }

    #[derive(Default)]
    struct Vast {
        length: u64,
        position: u64,
        pieces: Vec<(u64, Vec<u8>)>,
    }

    impl Read for Vast {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    impl Seek for Vast {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            let SeekFrom::Start(start) = position else {
                return Err(io::ErrorKind::Unsupported.into());
            };
            self.position = start;
            Ok(start)
        }
    }

    impl Write for Vast {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            if buffer.len() < 1024 * 1024 {
                self.pieces.push((self.position, buffer.to_vec()));
            }
            self.position += buffer.len() as u64;
            self.length = self.length.max(self.position);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Storage for &mut Vast {
        fn cut(&mut self, length: u64) -> io::Result<()> {
            assert_eq!(self.length, length);
            Ok(())
        }

        fn sync(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn offsets_and_size_go_beyond_four_gigabytes() {
        const LARGE: usize = 48 * 1024 * 1024;
        let mut disk = Vast::default();
        let mut container = Container::create(&mut disk, formats(None, true));
        for index in 0..120 {
            let mut packet = sound(index);
            packet.bytes = vec![0; LARGE];
            container.write(packet).unwrap();
        }
        let written = container.length();
        container.finish(seconds(9)).unwrap();
        let (reserve, header) = &disk.pieces[disk.pieces.len() - 1];
        let (start, movie) = &disk.pieces[disk.pieces.len() - 2];
        assert_eq!(number(header, 0), 1);
        assert_eq!(&header[4..8], b"mdat");
        assert_eq!(reserve + long_number(header, 8), *start);
        assert!(*start > 120 * LARGE as u64 && *start - written < 1000);
        let audio = track_in(inside(movie, "moov/trak"));
        assert_eq!(audio.samples.len(), 120);
        assert!(audio.samples[119].offset > u32::MAX.into());
        assert_eq!(audio.samples[119].offset + LARGE as u64, *start);
    }
}

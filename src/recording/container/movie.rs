use std::io::{self, BufWriter, SeekFrom, Write};

use super::boxes::{Boxes, HEADER, Kind, WIDE_SIZE};
use super::index::{Entry, Index};
use super::{Storage, damaged};
use crate::recording::packet::Track;
use crate::recording::timeline::{MediaTime, SECOND};

pub const VIDEO_SCALE: u32 = 90_000;
pub const RESERVE: usize = 16;
pub const RUN_FLAGS: u32 = 0x701;
pub const KEY_SAMPLE: u32 = 0x0200_0000;
const OTHER_SAMPLE: u32 = 0x0101_0000;
const MOVIE_SCALE: u32 = 1000;
const NEXT_TRACK: u32 = 3;
const NO_LANGUAGE: u32 = 0x55C4 << 16;
const NORMAL_SPEED: u32 = 1 << 16;
const FULL_VOLUME: u16 = 1 << 8;
const PLAIN_MATRIX: [u32; 9] = [1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30];
const ENABLED_IN_MOVIE: u32 = 3;
const SAME_FILE: u32 = 1;
const OFFSETS_FROM_THE_FRAGMENT: u32 = 0x02_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub track: Track,
    pub scale: u32,
    pub width: u32,
    pub height: u32,
    pub entry: Vec<u8>,
}

pub struct Run<'a> {
    pub track: Track,
    pub start: u64,
    pub entries: &'a [Entry],
}

pub const fn number_of(track: Track) -> u32 {
    match track {
        Track::Video => 1,
        Track::Audio => 2,
    }
}

pub fn file_type(heads: &[&Head]) -> Vec<u8> {
    let mut boxes = Boxes::default();
    boxes.nest(b"ftyp", |inner| {
        inner.put(b"isom");
        inner.put_numbers(&[0x200]);
        inner.put(b"isomiso6mp42");
        for head in heads.iter().filter(|head| head.track == Track::Video) {
            inner.put(&head.entry[4..HEADER]);
        }
    });
    boxes.into_bytes()
}

pub fn reserve() -> Vec<u8> {
    let mut boxes = Boxes::default();
    boxes.nest(b"free", |inner| inner.put_blank(RESERVE - HEADER));
    boxes.into_bytes()
}

pub fn opening(heads: &[&Head]) -> Vec<u8> {
    let empty = Index::default();
    let mut boxes = Boxes::default();
    boxes.nest(b"moov", |movie| {
        put_movie_header(movie, 0);
        for head in heads {
            put_track(movie, head, &empty);
        }
        movie.nest(b"mvex", |inner| {
            for head in heads {
                let number = number_of(head.track);
                inner.nest_versioned(b"trex", 0, 0, |inner| {
                    inner.put_numbers(&[number, 1, 0, 0, 0]);
                });
            }
        });
    });
    boxes.into_bytes()
}

pub fn fragment(sequence: u32, runs: &[Run]) -> Vec<u8> {
    let payload: u64 = runs.iter().map(Run::size).sum();
    let head_length = fragment_head(sequence, runs, 0).len() + HEADER;
    let mut bytes = fragment_head(sequence, runs, head_length as u32);
    let mut boxes = Boxes::default();
    boxes.nest(b"mdat", |inner| inner.leave_out(payload));
    bytes.extend(boxes.into_bytes());
    bytes
}

fn fragment_head(sequence: u32, runs: &[Run], mut offset: u32) -> Vec<u8> {
    let mut boxes = Boxes::default();
    boxes.nest(b"moof", |inner| {
        inner.nest_versioned(b"mfhd", 0, 0, |inner| inner.put_numbers(&[sequence]));
        for run in runs {
            inner.nest(b"traf", |inner| run.put(inner, offset));
            offset += run.size() as u32;
        }
    });
    boxes.into_bytes()
}

impl Run<'_> {
    pub fn size(&self) -> u64 {
        self.entries.iter().map(|entry| u64::from(entry.size)).sum()
    }

    fn put(&self, boxes: &mut Boxes, offset: u32) {
        boxes.nest_versioned(b"tfhd", 0, OFFSETS_FROM_THE_FRAGMENT, |inner| {
            inner.put_numbers(&[number_of(self.track)]);
        });
        boxes.nest_versioned(b"tfdt", 1, 0, |inner| inner.put(&self.start.to_be_bytes()));
        boxes.nest_versioned(b"trun", 0, RUN_FLAGS, |inner| {
            inner.put_numbers(&[self.entries.len() as u32, offset]);
            for entry in self.entries {
                let is_other = self.track == Track::Video && !entry.is_key;
                let flags = if is_other { OTHER_SAMPLE } else { KEY_SAMPLE };
                inner.put_numbers(&[entry.duration, entry.size, flags]);
            }
        });
    }
}

pub fn seal<S: Storage>(
    storage: &mut S,
    reserve: u64,
    end: u64,
    tracks: &[(&Head, &Index)],
) -> io::Result<MediaTime> {
    let length = tracks
        .iter()
        .map(|(head, index)| media_time(index.length(), head.scale))
        .max()
        .ok_or_else(|| damaged("the recording is empty"))?;
    storage.cut(end)?;
    storage.seek(SeekFrom::Start(end))?;
    let mut output = BufWriter::new(&mut *storage);
    write_movie(&mut output, tracks)?;
    output.flush()?;
    drop(output);
    storage.sync()?;
    let mut wide_header = Boxes::default();
    wide_header.put_numbers(&[WIDE_SIZE]);
    wide_header.put(b"mdat");
    wide_header.put(&(end - reserve).to_be_bytes());
    storage.seek(SeekFrom::Start(reserve))?;
    storage.write_all(&wide_header.into_bytes())?;
    storage.sync()?;
    Ok(length)
}

pub fn media_time(ticks: u64, scale: u32) -> MediaTime {
    let time = i128::from(ticks) * i128::from(SECOND) / i128::from(scale.max(1));
    MediaTime(time.try_into().unwrap_or(i64::MAX))
}

fn write_movie(output: &mut impl Write, tracks: &[(&Head, &Index)]) -> io::Result<()> {
    let duration = tracks
        .iter()
        .map(|(head, index)| movie_duration(head, index))
        .max();
    let mut places = Vec::new();
    let mut boxes = Boxes::default();
    boxes.nest(b"moov", |movie| {
        put_movie_header(movie, duration.unwrap_or_default());
        for (head, index) in tracks {
            put_track(movie, head, index);
            places.push(movie.length());
        }
    });
    let bytes = boxes.into_bytes();
    let mut written = 0;
    for (place, (_, index)) in places.into_iter().zip(tracks) {
        output.write_all(&bytes[written..place])?;
        index.write_sizes(output)?;
        written = place;
    }
    output.write_all(&bytes[written..])
}

fn movie_duration(head: &Head, index: &Index) -> u32 {
    let duration = index.length() * u64::from(MOVIE_SCALE);
    duration
        .div_ceil(head.scale.into())
        .try_into()
        .unwrap_or(u32::MAX)
}

fn put_movie_header(boxes: &mut Boxes, duration: u32) {
    boxes.nest_versioned(b"mvhd", 0, 0, |inner| {
        inner.put_numbers(&[0, 0, MOVIE_SCALE, duration, NORMAL_SPEED]);
        inner.put(&FULL_VOLUME.to_be_bytes());
        inner.put_blank(10);
        inner.put_numbers(&PLAIN_MATRIX);
        inner.put_blank(24);
        inner.put_numbers(&[NEXT_TRACK]);
    });
}

fn put_track(boxes: &mut Boxes, head: &Head, index: &Index) {
    let (handler, media_kind, media_flags, volume): (&Kind, &Kind, u32, u16) = match head.track {
        Track::Video => (b"vide", b"vmhd", 1, 0),
        Track::Audio => (b"soun", b"smhd", 0, FULL_VOLUME),
    };
    let media_blank = if head.track == Track::Video { 8 } else { 4 };
    boxes.nest(b"trak", |track| {
        track.nest_versioned(b"tkhd", 0, ENABLED_IN_MOVIE, |inner| {
            let duration = movie_duration(head, index);
            inner.put_numbers(&[0, 0, number_of(head.track), 0, duration, 0, 0, 0]);
            inner.put(&volume.to_be_bytes());
            inner.put_blank(2);
            inner.put_numbers(&PLAIN_MATRIX);
            inner.put_numbers(&[head.width << 16, head.height << 16]);
        });
        track.nest(b"mdia", |media| {
            media.nest_versioned(b"mdhd", 1, 0, |inner| {
                inner.put_blank(16);
                inner.put_numbers(&[head.scale]);
                inner.put(&index.length().to_be_bytes());
                inner.put_numbers(&[NO_LANGUAGE]);
            });
            media.nest_versioned(b"hdlr", 0, 0, |inner| {
                inner.put_blank(4);
                inner.put(handler);
                inner.put_blank(13);
            });
            media.nest(b"minf", |information| {
                information.nest_versioned(media_kind, 0, media_flags, |inner| {
                    inner.put_blank(media_blank);
                });
                information.nest(b"dinf", |inner| {
                    inner.nest_versioned(b"dref", 0, 0, |inner| {
                        inner.put_numbers(&[1]);
                        inner.nest_versioned(b"url ", 0, SAME_FILE, |_| {});
                    });
                });
                information.nest(b"stbl", |tables| {
                    tables.nest_versioned(b"stsd", 0, 0, |inner| {
                        inner.put_numbers(&[1]);
                        inner.put(&head.entry);
                    });
                    index.put_tables(tables);
                });
            });
        });
    });
}

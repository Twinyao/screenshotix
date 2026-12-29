use std::io::{self, SeekFrom};

use super::boxes::{self, Fields, HEADER, Kind, WIDE_SIZE};
use super::index::{Entry, Index};
use super::movie::{self, Head, KEY_SAMPLE, RESERVE, RUN_FLAGS, media_time};
use super::{Storage, damaged};
use crate::recording::packet::Track;
use crate::recording::timeline::MediaTime;

const LARGEST_HEAD: u64 = 64 * 1024 * 1024;
const DISK_PAGE: u64 = 4096;
const SHORTEST_TAIL: u64 = 64;
const TRACKS: [Track; 2] = [Track::Video, Track::Audio];
const WIDE_HEADER: u64 = 16;
const MOVIE_DURATION_PLACE: u64 = 28;

struct Section {
    kind: Kind,
    start: u64,
    size: u64,
}

impl Section {
    const fn end(&self) -> u64 {
        self.start + self.size
    }
}

struct Part {
    head: Head,
    index: Index,
}

struct Run {
    track: Track,
    offset: u64,
    entries: Vec<Entry>,
}

struct Fragment {
    end: u64,
    runs: Vec<Run>,
}

pub fn recover<S: Storage>(mut storage: S) -> io::Result<MediaTime> {
    let length = storage.seek(SeekFrom::End(0))?;
    let reserve = expected(&mut storage, 0, length, b"ftyp")?.end();
    if let Some(duration) = finished_duration(&mut storage, reserve, length)? {
        return Ok(duration);
    }
    let opening = expected(&mut storage, reserve + RESERVE as u64, length, b"moov")?;
    let mut parts = read_parts(&mut storage, &opening)?;
    let end = collect_fragments(&mut storage, opening.end(), length, &mut parts)?;
    let tracks: Vec<_> = parts
        .iter()
        .filter(|part| !part.index.is_empty())
        .map(|part| (&part.head, &part.index))
        .collect();
    movie::seal(&mut storage, reserve, end, &tracks)
}

fn expected<S: Storage>(
    storage: &mut S,
    start: u64,
    length: u64,
    kind: &Kind,
) -> io::Result<Section> {
    section(storage, start, length)?
        .filter(|section| section.kind == *kind)
        .ok_or_else(nothing_to_recover)
}

fn read_parts<S: Storage>(storage: &mut S, opening: &Section) -> io::Result<Vec<Part>> {
    if opening.size > LARGEST_HEAD {
        return Err(nothing_to_recover());
    }
    let content = read(storage, opening)?;
    let parts = boxes::children(&content, b"trak")
        .into_iter()
        .filter_map(read_head)
        .map(|head| Part {
            head,
            index: Index::default(),
        })
        .collect();
    Ok(parts)
}

fn collect_fragments<S: Storage>(
    storage: &mut S,
    start: u64,
    length: u64,
    parts: &mut [Part],
) -> io::Result<u64> {
    let mut end = start;
    let mut sequence = 1;
    while let Some(fragment) = next_fragment(storage, end, length, sequence, parts)? {
        for run in &fragment.runs {
            for part in parts.iter_mut() {
                if part.head.track == run.track {
                    part.index.add(run.offset, &run.entries);
                }
            }
        }
        end = fragment.end;
        sequence += 1;
    }
    Ok(end)
}

fn nothing_to_recover() -> io::Error {
    damaged("the file has nothing to recover")
}

fn finished_duration<S: Storage>(
    storage: &mut S,
    reserve: u64,
    length: u64,
) -> io::Result<Option<MediaTime>> {
    let Some(data) = section(storage, reserve, length)? else {
        return Ok(None);
    };
    let Some(movie) = section(storage, data.end(), length)? else {
        return Ok(None);
    };
    if data.kind != *b"mdat" || movie.kind != *b"moov" || movie.end() != length {
        return Ok(None);
    }
    let place = movie.start + MOVIE_DURATION_PLACE;
    let mut fields = [0; 8];
    if place + fields.len() as u64 > length {
        return Ok(None);
    }
    storage.seek(SeekFrom::Start(place))?;
    storage.read_exact(&mut fields)?;
    let mut fields = Fields(&fields);
    let duration = fields
        .number()
        .zip(fields.number())
        .map(|(scale, duration)| media_time(duration.into(), scale));
    Ok(duration)
}

fn section<S: Storage>(storage: &mut S, start: u64, length: u64) -> io::Result<Option<Section>> {
    if start.saturating_add(HEADER as u64) > length {
        return Ok(None);
    }
    storage.seek(SeekFrom::Start(start))?;
    let (mut size, mut kind) = ([0; 4], Kind::default());
    storage.read_exact(&mut size)?;
    storage.read_exact(&mut kind)?;
    let short_size = u32::from_be_bytes(size);
    let (size, smallest) = if short_size == WIDE_SIZE && start + WIDE_HEADER <= length {
        let mut size = [0; 8];
        storage.read_exact(&mut size)?;
        (u64::from_be_bytes(size), WIDE_HEADER)
    } else {
        (short_size.into(), HEADER as u64)
    };
    let is_whole = start.checked_add(size).is_some_and(|end| end <= length);
    Ok((size >= smallest && is_whole).then_some(Section { kind, start, size }))
}

fn read<S: Storage>(storage: &mut S, section: &Section) -> io::Result<Vec<u8>> {
    let mut content = vec![0; section.size as usize - HEADER];
    storage.seek(SeekFrom::Start(section.start + HEADER as u64))?;
    storage.read_exact(&mut content)?;
    Ok(content)
}

fn next_fragment<S: Storage>(
    storage: &mut S,
    start: u64,
    length: u64,
    sequence: u32,
    parts: &[Part],
) -> io::Result<Option<Fragment>> {
    let Some(head) = section(storage, start, length)? else {
        return Ok(None);
    };
    if head.kind != *b"moof" || head.size > LARGEST_HEAD {
        return Ok(None);
    }
    let Some(data) = section(storage, head.end(), length)? else {
        return Ok(None);
    };
    if data.kind != *b"mdat" {
        return Ok(None);
    }
    let next = section(storage, data.end(), length)?;
    let is_last = next.is_none_or(|next| next.kind != *b"moof" && next.kind != *b"moov");
    if is_last && is_tail_blank(storage, &data)? {
        return Ok(None);
    }
    let content = read(storage, &head)?;
    let runs = read_runs(&content, &data, sequence, parts);
    Ok(runs.map(|runs| Fragment {
        end: data.end(),
        runs,
    }))
}

fn is_tail_blank<S: Storage>(storage: &mut S, data: &Section) -> io::Result<bool> {
    let page = (data.end() - SHORTEST_TAIL) / DISK_PAGE * DISK_PAGE;
    let start = page.max(data.start + HEADER as u64);
    let mut tail = vec![0; (data.end() - start) as usize];
    storage.seek(SeekFrom::Start(start))?;
    storage.read_exact(&mut tail)?;
    Ok(tail.iter().all(|byte| *byte == 0))
}

fn read_runs(content: &[u8], data: &Section, sequence: u32, parts: &[Part]) -> Option<Vec<Run>> {
    let mut fields = Fields(boxes::child(content, b"mfhd")?);
    if fields.number()? != 0 || fields.number()? != sequence {
        return None;
    }
    let mut offset = data.start + HEADER as u64;
    let mut runs = Vec::new();
    for fragment in boxes::children(content, b"traf") {
        let mut fields = Fields(boxes::child(fragment, b"tfhd")?.get(4..)?);
        let track = track_of(fields.number()?)?;
        let entries = read_entries(boxes::child(fragment, b"trun")?, track)?;
        let part = parts.iter().find(|part| part.head.track == track)?;
        let mut fields = Fields(boxes::child(fragment, b"tfdt")?.get(4..)?);
        if fields.long_number()? != part.index.length() {
            return None;
        }
        let size: u64 = entries.iter().map(|entry| u64::from(entry.size)).sum();
        runs.push(Run {
            track,
            offset,
            entries,
        });
        offset += size;
    }
    (offset == data.end()).then_some(runs)
}

fn read_entries(content: &[u8], track: Track) -> Option<Vec<Entry>> {
    let mut fields = Fields(content);
    if fields.number()? != RUN_FLAGS {
        return None;
    }
    let count = fields.number()?;
    fields.number()?;
    (0..count)
        .map(|_| {
            Some(Entry {
                duration: fields.number()?,
                size: fields.number()?,
                is_key: fields.number()? == KEY_SAMPLE && track == Track::Video,
            })
        })
        .collect()
}

fn track_of(number: u32) -> Option<Track> {
    TRACKS
        .into_iter()
        .find(|track| movie::number_of(*track) == number)
}

fn read_head(content: &[u8]) -> Option<Head> {
    let header = boxes::child(content, b"tkhd")?;
    let track = track_of(Fields(header.get(12..)?).number()?)?;
    let mut size = Fields(header.get(76..)?);
    let (width, height) = (size.number()? >> 16, size.number()? >> 16);
    let media = boxes::child(content, b"mdia")?;
    let scale = Fields(boxes::child(media, b"mdhd")?.get(20..)?)
        .number()
        .filter(|scale| *scale != 0)?;
    let entries = boxes::descendant(media, &[b"minf", b"stbl", b"stsd"])?;
    Some(Head {
        track,
        scale,
        width,
        height,
        entry: entries.get(8..)?.to_vec(),
    })
}

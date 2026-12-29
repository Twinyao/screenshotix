use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub start: u64,
    pub duration: u64,
    pub is_key: bool,
    pub offset: u64,
    pub size: u64,
}

#[derive(Debug)]
pub struct Found {
    pub number: u32,
    pub scale: u32,
    pub duration: u64,
    pub samples: Vec<Shown>,
}

pub fn number(bytes: &[u8], place: usize) -> u32 {
    u32::from_be_bytes(bytes[place..place + 4].try_into().unwrap())
}

pub fn long_number(bytes: &[u8], place: usize) -> u64 {
    u64::from_be_bytes(bytes[place..place + 8].try_into().unwrap())
}

pub fn atoms(bytes: &[u8]) -> Vec<(String, usize, &[u8])> {
    let mut found = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let (mut size, mut head) = (number(bytes, start) as usize, 8);
        if size == 1 {
            (size, head) = (long_number(bytes, start + 8) as usize, 16);
        }
        let name = String::from_utf8(bytes[start + 4..start + 8].to_vec()).unwrap();
        found.push((name, start, &bytes[start + head..start + size]));
        start += size;
    }
    assert_eq!(start, bytes.len());
    found
}

pub fn names(bytes: &[u8]) -> Vec<String> {
    atoms(bytes).into_iter().map(|(name, ..)| name).collect()
}

pub fn all<'a>(bytes: &'a [u8], wanted: &str) -> Vec<&'a [u8]> {
    atoms(bytes)
        .into_iter()
        .filter(|(name, ..)| name == wanted)
        .map(|(_, _, content)| content)
        .collect()
}

pub fn inside<'a>(bytes: &'a [u8], path: &str) -> &'a [u8] {
    path.split('/').fold(bytes, |content, name| {
        let [only] = all(content, name)[..] else {
            panic!("{name} of {path}");
        };
        only
    })
}

pub fn rows<const WIDTH: usize>(table: &[u8]) -> Vec<[u32; WIDTH]> {
    let count = number(table, 4) as usize;
    assert_eq!(table.len(), 8 + count * WIDTH * 4);
    (0..count)
        .map(|row| std::array::from_fn(|column| number(table, 8 + (row * WIDTH + column) * 4)))
        .collect()
}

pub fn track_in(trak: &[u8]) -> Found {
    let header = inside(trak, "mdia/mdhd");
    let tables = inside(trak, "mdia/minf/stbl");
    let sizes = inside(tables, "stsz");
    let count = number(sizes, 8) as usize;
    assert_eq!(sizes.len(), 12 + count * 4);
    let durations: Vec<u32> = rows::<2>(inside(tables, "stts"))
        .into_iter()
        .flat_map(|[count, duration]| vec![duration; count as usize])
        .collect();
    assert_eq!(durations.len(), count);
    let keys: Option<HashSet<u32>> = all(tables, "stss")
        .first()
        .map(|table| rows::<1>(table).into_iter().flatten().collect());
    let lengths = rows::<3>(inside(tables, "stsc"));
    let offsets = inside(tables, "co64");
    let mut samples = Vec::new();
    let mut start = 0;
    for chunk in 0..number(offsets, 4) {
        let mut offset = long_number(offsets, 8 + chunk as usize * 8);
        let length = lengths.iter().rfind(|[first, ..]| *first <= chunk + 1);
        for _ in 0..length.unwrap()[1] {
            let index = samples.len();
            let shown = Shown {
                start,
                duration: durations[index].into(),
                is_key: keys
                    .as_ref()
                    .is_none_or(|keys| keys.contains(&(index as u32 + 1))),
                offset,
                size: number(sizes, 12 + index * 4).into(),
            };
            start += shown.duration;
            offset += shown.size;
            samples.push(shown);
        }
    }
    assert_eq!(samples.len(), count);
    Found {
        number: number(inside(trak, "tkhd"), 12),
        scale: number(header, 20),
        duration: long_number(header, 24),
        samples,
    }
}

pub fn finished(bytes: &[u8]) -> Vec<Found> {
    assert_eq!(names(bytes), ["ftyp", "mdat", "moov"]);
    let movie = inside(bytes, "moov");
    assert!(all(movie, "mvex").is_empty());
    let found: Vec<Found> = all(movie, "trak").into_iter().map(track_in).collect();
    for track in &found {
        let total: u64 = track.samples.iter().map(|sample| sample.duration).sum();
        assert_eq!(total, track.duration);
    }
    found
}

pub fn growing(bytes: &[u8]) -> Vec<Vec<Shown>> {
    let mut found = vec![Vec::new(), Vec::new()];
    for (name, place, content) in atoms(bytes) {
        if name != "moof" {
            continue;
        }
        for fragment in all(content, "traf") {
            let track = number(inside(fragment, "tfhd"), 4) as usize - 1;
            let run = inside(fragment, "trun");
            let mut start = long_number(inside(fragment, "tfdt"), 4);
            let mut offset = place as u64 + u64::from(number(run, 8));
            for row in 0..number(run, 4) as usize {
                let [duration, size, flags] =
                    std::array::from_fn(|column| number(run, 12 + (row * 3 + column) * 4));
                found[track].push(Shown {
                    start,
                    duration: duration.into(),
                    is_key: flags & 0x0001_0000 == 0,
                    offset,
                    size: size.into(),
                });
                start += u64::from(duration);
                offset += u64::from(size);
            }
        }
    }
    found
}

pub fn contents<'a>(bytes: &'a [u8], samples: &[Shown]) -> Vec<&'a [u8]> {
    samples
        .iter()
        .map(|sample| &bytes[sample.offset as usize..(sample.offset + sample.size) as usize])
        .collect()
}

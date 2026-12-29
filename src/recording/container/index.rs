use std::io::{self, Write};

use super::boxes::Boxes;
use super::numbers::{MORE, put_compact, take_compact};

const DESCRIPTION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub duration: u32,
    pub size: u32,
    pub is_key: bool,
}

#[derive(Debug)]
struct Step {
    count: u32,
    duration: u32,
}

#[derive(Debug)]
struct Chunk {
    offset: u64,
    count: u32,
}

#[derive(Debug, Default)]
pub struct Index {
    sizes: Vec<u8>,
    count: u32,
    steps: Vec<Step>,
    keys: Vec<u32>,
    chunks: Vec<Chunk>,
    length: u64,
}

impl Index {
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub const fn length(&self) -> u64 {
        self.length
    }

    pub const fn sizes_length(&self) -> u64 {
        self.count as u64 * size_of::<u32>() as u64
    }

    pub fn add(&mut self, offset: u64, entries: &[Entry]) {
        if entries.is_empty() {
            return;
        }
        self.chunks.push(Chunk {
            offset,
            count: entries.len() as u32,
        });
        for entry in entries {
            put_compact(&mut self.sizes, entry.size);
            self.count += 1;
            if entry.is_key {
                self.keys.push(self.count);
            }
            self.add_step(entry.duration);
        }
    }

    pub fn end_at(&mut self, end: u64) {
        while let Some(step) = self.steps.last() {
            let duration = step.duration;
            let start = self.length - u64::from(duration);
            if start < end {
                self.remove_step();
                self.add_step(duration.min((end - start).try_into().unwrap_or(duration)));
                return;
            }
            self.remove_last();
        }
    }

    fn add_step(&mut self, duration: u32) {
        self.length += u64::from(duration);
        match self.steps.last_mut() {
            Some(step) if step.duration == duration => step.count += 1,
            _ => self.steps.push(Step { count: 1, duration }),
        }
    }

    fn remove_step(&mut self) {
        if let Some(step) = self.steps.last_mut() {
            self.length -= u64::from(step.duration);
            step.count -= 1;
        }
        self.steps.pop_if(|step| step.count == 0);
    }

    fn remove_last(&mut self) {
        self.remove_step();
        self.sizes.pop();
        while self.sizes.last().is_some_and(|byte| byte & MORE != 0) {
            self.sizes.pop();
        }
        self.keys.pop_if(|key| *key == self.count);
        self.count -= 1;
        if let Some(chunk) = self.chunks.last_mut() {
            chunk.count -= 1;
        }
        self.chunks.pop_if(|chunk| chunk.count == 0);
    }

    pub fn put_tables(&self, boxes: &mut Boxes) {
        boxes.nest_versioned(b"stts", 0, 0, |table| {
            table.put_numbers(&[self.steps.len() as u32]);
            for step in &self.steps {
                table.put_numbers(&[step.count, step.duration]);
            }
        });
        if !self.keys.is_empty() {
            boxes.nest_versioned(b"stss", 0, 0, |table| {
                table.put_numbers(&[self.keys.len() as u32]);
                table.put_numbers(&self.keys);
            });
        }
        boxes.nest_versioned(b"stsc", 0, 0, |table| self.put_chunk_lengths(table));
        boxes.nest_versioned(b"co64", 0, 0, |table| {
            table.put_numbers(&[self.chunks.len() as u32]);
            for chunk in &self.chunks {
                table.put(&chunk.offset.to_be_bytes());
            }
        });
        boxes.nest_versioned(b"stsz", 0, 0, |table| {
            table.put_numbers(&[0, self.count]);
            table.leave_out(self.sizes_length());
        });
    }

    fn put_chunk_lengths(&self, table: &mut Boxes) {
        let mut lengths: Vec<[u32; 3]> = Vec::new();
        for (number, chunk) in (1..).zip(&self.chunks) {
            if lengths.last().is_none_or(|last| last[1] != chunk.count) {
                lengths.push([number, chunk.count, DESCRIPTION]);
            }
        }
        table.put_numbers(&[lengths.len() as u32]);
        table.put_numbers(lengths.as_flattened());
    }

    pub fn write_sizes(&self, output: &mut impl Write) -> io::Result<()> {
        let mut sizes = self.sizes.as_slice();
        while let Some(size) = take_compact(&mut sizes) {
            output.write_all(&size.to_be_bytes())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(duration: u32, size: u32, is_key: bool) -> Entry {
        Entry {
            duration,
            size,
            is_key,
        }
    }

    fn sizes(index: &Index) -> Vec<u32> {
        let mut bytes = Vec::new();
        index.write_sizes(&mut bytes).unwrap();
        assert_eq!(bytes.len() as u64, index.sizes_length());
        bytes
            .as_chunks()
            .0
            .iter()
            .map(|size| u32::from_be_bytes(*size))
            .collect()
    }

    #[test]
    fn samples_after_the_end_are_taken_back() {
        let mut index = Index::default();
        index.add(50, &[entry(10, 300, true), entry(10, 127, false)]);
        index.add(900, &[entry(10, 70_000, true), entry(10, 128, false)]);
        assert_eq!((index.length(), index.count), (40, 4));
        index.end_at(35);
        assert_eq!((index.length(), index.count), (35, 4));
        index.end_at(20);
        assert_eq!((index.length(), index.count), (20, 2));
        assert_eq!(sizes(&index), [300, 127]);
        assert_eq!(index.keys, [1]);
        assert_eq!(index.chunks.len(), 1);
        index.end_at(5);
        assert_eq!((index.length(), index.count), (5, 1));
        index.end_at(0);
        assert!(index.is_empty() && index.chunks.is_empty() && index.sizes.is_empty());
    }

    #[test]
    fn end_after_the_last_sample_changes_nothing() {
        let mut index = Index::default();
        index.add(0, &[entry(10, 1, true), entry(20, 2, false)]);
        index.end_at(u64::MAX);
        assert_eq!((index.length(), index.count), (30, 2));
    }

    #[test]
    fn four_hours_at_240_frames_take_a_few_bytes_a_frame() {
        let mut index = Index::default();
        let second: Vec<Entry> = (0..240)
            .map(|number| entry(375, 26_000 + number, number == 0))
            .collect();
        for number in 0..4 * 3600 {
            index.add(number * 6_300_000, &second);
        }
        let taken = index.sizes.capacity()
            + index.steps.capacity() * size_of::<Step>()
            + index.keys.capacity() * size_of::<u32>()
            + index.chunks.capacity() * size_of::<Chunk>();
        assert!(taken < 6 * index.count as usize, "{taken}");
        assert_eq!(index.steps.len(), 1);
        assert_eq!(index.length(), 4 * 3600 * 90_000);
    }
}

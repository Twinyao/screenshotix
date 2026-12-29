pub const HEADER: usize = 8;
pub const WIDE_SIZE: u32 = 1;

pub type Kind = [u8; 4];

#[derive(Default)]
pub struct Boxes {
    bytes: Vec<u8>,
    absent: u64,
}

impl Boxes {
    pub fn put(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    pub fn put_blank(&mut self, count: usize) {
        self.bytes.resize(self.bytes.len() + count, 0);
    }

    pub fn put_numbers(&mut self, numbers: &[u32]) {
        for number in numbers {
            self.put(&number.to_be_bytes());
        }
    }

    pub fn nest(&mut self, kind: &Kind, fill: impl FnOnce(&mut Self)) {
        let (start, absent) = (self.bytes.len(), self.absent);
        self.put_numbers(&[0]);
        self.put(kind);
        fill(self);
        let size = (self.bytes.len() - start) as u64 + self.absent - absent;
        self.bytes[start..start + 4].copy_from_slice(&(size as u32).to_be_bytes());
    }

    pub fn nest_versioned(
        &mut self,
        kind: &Kind,
        version: u8,
        flags: u32,
        fill: impl FnOnce(&mut Self),
    ) {
        self.nest(kind, |inner| {
            inner.put_numbers(&[u32::from(version) << 24 | flags]);
            fill(inner);
        });
    }

    pub const fn leave_out(&mut self, count: u64) {
        self.absent += count;
    }

    pub const fn length(&self) -> usize {
        self.bytes.len()
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

pub fn child<'a>(mut bytes: &'a [u8], wanted: &Kind) -> Option<&'a [u8]> {
    loop {
        let (kind, content, rest) = split_box(bytes)?;
        if kind == *wanted {
            return Some(content);
        }
        bytes = rest;
    }
}

pub fn descendant<'a>(bytes: &'a [u8], path: &[&Kind]) -> Option<&'a [u8]> {
    path.iter()
        .try_fold(bytes, |content, kind| child(content, kind))
}

pub fn children<'a>(mut bytes: &'a [u8], wanted: &Kind) -> Vec<&'a [u8]> {
    let mut found = Vec::new();
    while let Some((kind, content, rest)) = split_box(bytes) {
        if kind == *wanted {
            found.push(content);
        }
        bytes = rest;
    }
    found
}

fn split_box(bytes: &[u8]) -> Option<(Kind, &[u8], &[u8])> {
    let mut fields = Fields(bytes);
    let size = fields.number()? as usize;
    let kind = fields.take()?;
    let whole = bytes.get(..size)?;
    Some((kind, whole.get(HEADER..)?, &bytes[size..]))
}

pub struct Fields<'a>(pub &'a [u8]);

impl Fields<'_> {
    pub fn take<const COUNT: usize>(&mut self) -> Option<[u8; COUNT]> {
        let (taken, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*taken)
    }

    pub fn number(&mut self) -> Option<u32> {
        self.take().map(u32::from_be_bytes)
    }

    pub fn long_number(&mut self) -> Option<u64> {
        self.take().map(u64::from_be_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_boxes_are_found_again_with_their_sizes() {
        let mut boxes = Boxes::default();
        boxes.nest(b"moov", |inner| {
            inner.nest(b"free", |_| {});
            inner.nest_versioned(b"mvhd", 1, 7, |inner| inner.put_numbers(&[42]));
        });
        let bytes = boxes.into_bytes();
        assert_eq!(bytes.len(), 32);
        assert_eq!(
            descendant(&bytes, &[b"moov", b"mvhd"]),
            Some([1, 0, 0, 7, 0, 0, 0, 42].as_slice())
        );
        assert_eq!(child(&bytes, b"mdat"), None);
    }

    #[test]
    fn bytes_written_later_count_in_every_box_around_them() {
        let mut boxes = Boxes::default();
        boxes.nest(b"moov", |inner| {
            inner.nest(b"stsz", |inner| inner.leave_out(100));
            inner.nest(b"free", |_| {});
        });
        let bytes = boxes.into_bytes();
        assert_eq!(bytes[..4], 124_u32.to_be_bytes());
        assert_eq!(bytes[8..12], 108_u32.to_be_bytes());
        assert_eq!(bytes[16..20], 8_u32.to_be_bytes());
    }

    #[test]
    fn damaged_sizes_end_the_search() {
        for size in [0_u32, 7, 9, u32::MAX] {
            let mut bytes = size.to_be_bytes().to_vec();
            bytes.extend(b"moov");
            assert_eq!(child(&bytes, b"moov"), None);
            assert!(children(&bytes, b"moov").is_empty());
        }
    }
}

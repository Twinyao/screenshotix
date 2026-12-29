const PAYLOAD_BITS: u32 = 7;
pub const MORE: u8 = 0x80;

pub fn put_compact(bytes: &mut Vec<u8>, mut number: u32) {
    while number >= MORE.into() {
        bytes.push(number as u8 | MORE);
        number >>= PAYLOAD_BITS;
    }
    bytes.push(number as u8);
}

pub fn take_compact(bytes: &mut &[u8]) -> Option<u32> {
    let mut number = 0_u64;
    for shift in (0..u64::BITS).step_by(PAYLOAD_BITS as usize) {
        let (byte, rest) = bytes.split_first()?;
        *bytes = rest;
        number |= u64::from(byte & !MORE) << shift;
        if byte & MORE == 0 {
            return number.try_into().ok();
        }
    }
    None
}

pub struct Bits<'a> {
    bytes: &'a [u8],
    pub position: usize,
}

impl<'a> Bits<'a> {
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    pub fn take(&mut self, count: usize) -> Option<u32> {
        (0..count).try_fold(0, |number, _| {
            let byte = self.bytes.get(self.position / 8)?;
            let bit = byte >> (7 - self.position % 8) & 1;
            self.position += 1;
            Some(number << 1 | u32::from(bit))
        })
    }

    pub fn is_set(&mut self) -> Option<bool> {
        self.take(1).map(|bit| bit == 1)
    }
}

pub fn overwrite_bits(bytes: &mut [u8], position: usize, count: usize, number: u32) {
    for index in 0..count {
        let place = position + index;
        let mask = 0x80 >> (place % 8);
        if number >> (count - 1 - index) & 1 == 1 {
            bytes[place / 8] |= mask;
        } else {
            bytes[place / 8] &= !mask;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_number_comes_back_whole() {
        for number in [0, 1, 127, 128, 300, 16_383, 16_384, u32::MAX] {
            let mut bytes = Vec::new();
            put_compact(&mut bytes, number);
            let mut left = bytes.as_slice();
            assert_eq!(take_compact(&mut left), Some(number));
            assert!(left.is_empty());
        }
        assert_eq!(take_compact(&mut [0x80, 0x80].as_slice()), None);
        assert_eq!(take_compact(&mut [0xFF; 20].as_slice()), None);
        assert_eq!(take_compact(&mut [0x85, 0x80, 0x00].as_slice()), Some(5));
    }

    #[test]
    fn bits_are_read_and_replaced_across_bytes() {
        let mut bytes = [0b1010_0110, 0b1100_0011];
        let mut bits = Bits::new(&bytes);
        assert_eq!(bits.take(3), Some(0b101));
        assert_eq!(bits.is_set(), Some(false));
        assert_eq!(bits.take(8), Some(0b0110_1100));
        assert_eq!(bits.take(5), None);
        overwrite_bits(&mut bytes, 6, 4, 0b0101);
        assert_eq!(bytes, [0b1010_0101, 0b0100_0011]);
    }
}

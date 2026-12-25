use crate::geometry::Area;

pub const PIXEL_BYTES: usize = 4;
const BLUR_BLOCK: usize = 24;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Picture {
    pub const MAX_SIDE: u32 = 16_384;

    pub fn new(width: u32, height: u32, mut pixels: Vec<u8>) -> Self {
        pixels.resize(width as usize * height as usize * PIXEL_BYTES, 0);
        for pixel in pixels.as_chunks_mut::<PIXEL_BYTES>().0 {
            pixel[3] = u8::MAX;
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    pub const fn area(&self) -> Area {
        Area::sized(0.0, 0.0, self.width as f32, self.height as f32)
    }

    pub const fn row_bytes(&self) -> usize {
        self.width as usize * PIXEL_BYTES
    }

    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &[u8]> {
        self.pixels.chunks_exact(self.row_bytes().max(1))
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; PIXEL_BYTES] {
        let index = y as usize * self.width as usize + x as usize;
        self.pixels.as_chunks().0[index]
    }

    pub fn cropped(&self, area: &Area) -> Self {
        let area = area.cut_to(&self.area());
        let columns = area.left as usize * PIXEL_BYTES..area.right as usize * PIXEL_BYTES;
        let rows: Vec<&[u8]> = self
            .rows()
            .skip(area.top as usize)
            .take(area.height() as usize)
            .map(|row| &row[columns.clone()])
            .collect();
        Self {
            width: area.width() as u32,
            height: area.height() as u32,
            pixels: rows.concat(),
        }
    }

    pub const fn upright_size((width, height): (u32, u32), orientation: u16) -> (u32, u32) {
        match orientation {
            5..=8 => (height, width),
            _ => (width, height),
        }
    }

    pub fn upright(self, orientation: u16) -> Self {
        if !matches!(orientation, 2..=8) {
            return self;
        }
        let (right, bottom) = (self.width - 1, self.height - 1);
        let (width, height) = Self::upright_size((self.width, self.height), orientation);
        let mut pixels = Vec::with_capacity(self.pixels.len());
        for y in 0..height {
            for x in 0..width {
                let (from_x, from_y) = match orientation {
                    2 => (right - x, y),
                    3 => (right - x, bottom - y),
                    4 => (x, bottom - y),
                    5 => (y, x),
                    6 => (y, bottom - x),
                    7 => (right - y, bottom - x),
                    _ => (right - y, x),
                };
                pixels.extend(self.pixel(from_x, from_y));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn blurred(&self) -> Self {
        self.shrunk().softened()
    }

    pub const fn blurred_area(&self) -> Area {
        let width = self.width.next_multiple_of(BLUR_BLOCK as u32);
        let height = self.height.next_multiple_of(BLUR_BLOCK as u32);
        Area::sized(0.0, 0.0, width as f32, height as f32)
    }

    fn shrunk(&self) -> Self {
        let width = (self.width as usize).div_ceil(BLUR_BLOCK);
        let height = (self.height as usize).div_ceil(BLUR_BLOCK);
        let mut sums = vec![[0_u32; PIXEL_BYTES]; width * height];
        for (y, row) in self.rows().enumerate() {
            let line = &mut sums[y / BLUR_BLOCK * width..][..width];
            for (x, pixel) in row.as_chunks::<PIXEL_BYTES>().0.iter().enumerate() {
                let sum = &mut line[x / BLUR_BLOCK];
                for channel in 0..3 {
                    sum[channel] += u32::from(pixel[channel]);
                }
                sum[3] += 1;
            }
        }
        let pixels = sums
            .iter()
            .flat_map(|[blue, green, red, count]| {
                [blue / count, green / count, red / count, 255].map(|value| value as u8)
            })
            .collect();
        Self {
            width: width as u32,
            height: height as u32,
            pixels,
        }
    }

    fn softened(&self) -> Self {
        let mut pixels = Vec::with_capacity(self.pixels.len());
        for y in 0..self.height {
            for x in 0..self.width {
                pixels.extend(self.average_around(x, y));
            }
        }
        Self { pixels, ..*self }
    }

    fn average_around(&self, x: u32, y: u32) -> [u8; PIXEL_BYTES] {
        let mut sum = [0_u32; PIXEL_BYTES];
        let mut count = 0;
        for near_y in y.saturating_sub(1)..(y + 2).min(self.height) {
            for near_x in x.saturating_sub(1)..(x + 2).min(self.width) {
                for (total, value) in sum.iter_mut().zip(self.pixel(near_x, near_y)) {
                    *total += u32::from(value);
                }
                count += 1;
            }
        }
        sum.map(|total| (total / count) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(width: u32, height: u32) -> Picture {
        let pixels = (0..width * height)
            .flat_map(|index| [index as u8, 0, 0, 0])
            .collect();
        Picture::new(width, height, pixels)
    }

    #[test]
    fn crop_keeps_the_chosen_pixels() {
        let part = numbered(10, 10).cropped(&Area::sized(2.0, 3.0, 4.0, 2.0));
        assert_eq!((part.width, part.height), (4, 2));
        assert_eq!(part.pixel(0, 0), [32, 0, 0, 255]);
        assert_eq!(part.pixel(3, 1), [45, 0, 0, 255]);
    }

    #[test]
    fn crop_outside_the_picture_is_cut() {
        let part = numbered(10, 10).cropped(&Area::sized(8.0, -5.0, 40.0, 7.0));
        assert_eq!((part.width, part.height), (2, 2));
    }

    #[test]
    fn photo_is_turned_by_its_orientation() {
        for (orientation, width, expected) in [
            (0, 2, [0, 1, 2, 3, 4, 5]),
            (1, 2, [0, 1, 2, 3, 4, 5]),
            (2, 2, [1, 0, 3, 2, 5, 4]),
            (3, 2, [5, 4, 3, 2, 1, 0]),
            (4, 2, [4, 5, 2, 3, 0, 1]),
            (5, 3, [0, 2, 4, 1, 3, 5]),
            (6, 3, [4, 2, 0, 5, 3, 1]),
            (7, 3, [5, 3, 1, 4, 2, 0]),
            (8, 3, [1, 3, 5, 0, 2, 4]),
        ] {
            let turned = numbered(2, 3).upright(orientation);
            assert_eq!((turned.width, turned.height), (width, 6 / width));
            let numbers: Vec<u8> = turned.pixels.iter().copied().step_by(4).collect();
            assert_eq!(numbers, expected, "{orientation}");
        }
    }

    #[test]
    fn blur_mixes_neighbouring_pixels() {
        let stripes = (0..120 * 48)
            .flat_map(|index| [if index % 2 == 0 { 0 } else { 255 }, 0, 0, 0])
            .collect();
        let blurred = Picture::new(120, 48, stripes).blurred();
        assert_eq!((blurred.width, blurred.height), (5, 2));
        let mut pixels = blurred.pixels.as_chunks().0.iter();
        assert!(pixels.all(|pixel| *pixel == [127, 0, 0, 255]));
    }
}

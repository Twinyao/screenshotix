use std::ptr::null_mut;

use windows_sys::Win32::Graphics::Gdi::{
    BITMAP, CreateBitmap, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetIconInfo, HICON, ICONINFO,
};

use crate::capture::picture_format;
use crate::color::Color;
use crate::geometry::Point;
use crate::picture::{PIXEL_BYTES, Picture};

const RADIUS_SHARE: f32 = 0.27;
const GAP_SHARE: f32 = 0.08;
const COLOR_BITS: u32 = 32;

pub fn marked(icon: HICON) -> HICON {
    let mut parts = ICONINFO::default();
    if unsafe { GetIconInfo(icon, &raw mut parts) } == 0 {
        return null_mut();
    }
    let marked = picture_of(&parts).map_or(null_mut(), |picture| create(&add_mark(picture)));
    unsafe {
        DeleteObject(parts.hbmColor);
        DeleteObject(parts.hbmMask);
    }
    marked
}

fn add_mark(mut picture: Picture) -> Picture {
    let side = picture.width.min(picture.height) as f32;
    let radius = side * RADIUS_SHARE;
    let center = Point::new(
        picture.width as f32 - radius,
        picture.height as f32 - radius,
    );
    let [red, green, blue] = Color::RED.channels().map(f32::from);
    let ink = [blue, green, red];
    let width = picture.width as usize;
    for (index, pixel) in picture
        .pixels
        .as_chunks_mut::<PIXEL_BYTES>()
        .0
        .iter_mut()
        .enumerate()
    {
        let place = Point::new((index % width) as f32 + 0.5, (index / width) as f32 + 0.5);
        let distance = place.distance(center);
        let within = |radius: f32| (radius - distance + 0.5).clamp(0.0, 1.0);
        let mark = within(radius);
        let rest = f32::from(pixel[3]) / 255.0 * (1.0 - within(radius + side * GAP_SHARE));
        let alpha = mark + rest * (1.0 - mark);
        if alpha > 0.0 {
            for (channel, ink) in pixel.iter_mut().zip(ink) {
                let color = f32::from(*channel) * rest * (1.0 - mark) + ink * mark;
                *channel = (color / alpha).round() as u8;
            }
        }
        pixel[3] = (alpha * 255.0).round() as u8;
    }
    picture
}

fn picture_of(parts: &ICONINFO) -> Option<Picture> {
    let mut bitmap = BITMAP::default();
    let size = size_of::<BITMAP>() as i32;
    unsafe { GetObjectW(parts.hbmColor, size, (&raw mut bitmap).cast()) };
    let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
    let mut format = picture_format(width, height);
    let mut pixels = vec![0; width as usize * height as usize * PIXEL_BYTES];
    let lines = unsafe {
        let screen = GetDC(null_mut());
        let lines = GetDIBits(
            screen,
            parts.hbmColor,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &raw mut format,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), screen);
        lines
    };
    (lines > 0).then_some(Picture {
        width: width as u32,
        height: height as u32,
        pixels,
    })
}

fn create(picture: &Picture) -> HICON {
    let (width, height) = (picture.width as i32, picture.height as i32);
    let mask = vec![0_u8; picture.width.div_ceil(16) as usize * 2 * picture.height as usize];
    unsafe {
        let parts = ICONINFO {
            fIcon: 1,
            hbmColor: CreateBitmap(width, height, 1, COLOR_BITS, picture.pixels.as_ptr().cast()),
            hbmMask: CreateBitmap(width, height, 1, 1, mask.as_ptr().cast()),
            ..Default::default()
        };
        let icon = CreateIconIndirect(&raw const parts);
        DeleteObject(parts.hbmColor);
        DeleteObject(parts.hbmMask);
        icon
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

    use super::*;

    const SIDE: u32 = 32;
    const GREEN: [u8; PIXEL_BYTES] = [0, 255, 0, 255];
    const CLEAR: [u8; PIXEL_BYTES] = [0; PIXEL_BYTES];

    fn plain(pixel: [u8; PIXEL_BYTES]) -> Picture {
        Picture {
            width: SIDE,
            height: SIDE,
            pixels: pixel.repeat((SIDE * SIDE) as usize),
        }
    }

    fn pixel(picture: &Picture, x: u32, y: u32) -> [u8; PIXEL_BYTES] {
        let index = (y * picture.width + x) as usize;
        picture.pixels.as_chunks::<PIXEL_BYTES>().0[index]
    }

    fn red() -> [u8; PIXEL_BYTES] {
        let [red, green, blue] = Color::RED.channels();
        [blue, green, red, 255]
    }

    #[test]
    fn mark_lies_in_the_corner_with_a_clear_ring() {
        for ground in [GREEN, CLEAR] {
            let picture = add_mark(plain(ground));
            assert_eq!(pixel(&picture, 23, 23), red());
            assert_eq!(pixel(&picture, 31, 23), red());
            assert_eq!(pixel(&picture, 13, 23)[3], 0);
            assert_eq!(pixel(&picture, 8, 23), ground);
            assert_eq!(pixel(&picture, 0, 0), ground);
        }
    }

    #[test]
    fn marked_icon_keeps_the_size_and_the_rest_of_the_picture() {
        let icon = create(&plain(GREEN));
        let marked = marked(icon);
        let mut parts = ICONINFO::default();
        assert_ne!(unsafe { GetIconInfo(marked, &raw mut parts) }, 0);
        let picture = picture_of(&parts).unwrap();
        assert_eq!((picture.width, picture.height), (SIDE, SIDE));
        assert_eq!(picture.pixels, add_mark(plain(GREEN)).pixels);
        unsafe {
            DeleteObject(parts.hbmColor);
            DeleteObject(parts.hbmMask);
            DestroyIcon(icon);
            DestroyIcon(marked);
        }
    }

    #[test]
    fn missing_icon_stays_missing() {
        assert!(marked(null_mut()).is_null());
    }
}

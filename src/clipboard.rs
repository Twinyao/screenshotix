use std::ptr::null_mut;
use std::time::Duration;
use std::{io, thread};

use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
use windows_sys::Win32::UI::WindowsAndMessaging::{DefWindowProcW, DestroyWindow};

use crate::codec;
use crate::picture::{PIXEL_BYTES, Picture};
use crate::settings::Format;
use crate::win::{self, wide};

const OWNER_CLASS: &str = "ScreenshotixClipboard";
const ATTEMPTS: usize = 20;
const PAUSE: Duration = Duration::from_millis(25);
const PLANES: u32 = 1;
const BITS_PER_PIXEL: u32 = 24;

struct Clipboard;

impl Clipboard {
    fn open(owner: HWND) -> io::Result<Self> {
        let try_open = || win::check(unsafe { OpenClipboard(owner) } != 0).map(|()| Self);
        for _ in 1..ATTEMPTS {
            if let Ok(clipboard) = try_open() {
                return Ok(clipboard);
            }
            thread::sleep(PAUSE);
        }
        try_open()
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

pub fn write_picture(picture: &Picture) -> io::Result<()> {
    let compressed = codec::encode(picture, Format::Png).map_err(io::Error::other)?;
    let png = unsafe { RegisterClipboardFormatW(wide("PNG").as_ptr()) };
    replace(&[(png, &compressed), (u32::from(CF_DIB), &bitmap(picture))])
}

pub fn write_text(text: &str) -> io::Result<()> {
    let bytes: Vec<u8> = wide(text).into_iter().flat_map(u16::to_ne_bytes).collect();
    replace(&[(u32::from(CF_UNICODETEXT), &bytes)])
}

pub fn read_text() -> Option<String> {
    let _clipboard = Clipboard::open(null_mut()).ok()?;
    unsafe {
        let memory = GetClipboardData(u32::from(CF_UNICODETEXT));
        let start = GlobalLock(memory).cast::<u16>();
        if start.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(start, GlobalSize(memory) / size_of::<u16>());
        let text = win::from_wide(units).replace("\r\n", "\n");
        GlobalUnlock(memory);
        Some(text)
    }
}

fn replace(formats: &[(u32, &[u8])]) -> io::Result<()> {
    let owner = win::create_hidden_window(OWNER_CLASS, Some(DefWindowProcW))?;
    let result = Clipboard::open(owner).and_then(|_clipboard| {
        win::check(unsafe { EmptyClipboard() } != 0)?;
        formats
            .iter()
            .try_for_each(|(format, bytes)| put(*format, bytes))
    });
    unsafe { DestroyWindow(owner) };
    result
}

fn put(format: u32, bytes: &[u8]) -> io::Result<()> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        let start = GlobalLock(memory).cast::<u8>();
        if start.is_null() {
            return Err(io::Error::last_os_error());
        }
        start.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        GlobalUnlock(memory);
        if SetClipboardData(format, memory).is_null() {
            let error = io::Error::last_os_error();
            GlobalFree(memory);
            return Err(error);
        }
    }
    Ok(())
}

pub fn bitmap(picture: &Picture) -> Vec<u8> {
    let row = (picture.width as usize * 3).next_multiple_of(4);
    let image_size = row * picture.height as usize;
    let mut bytes = Vec::with_capacity(size_of::<BITMAPINFOHEADER>() + image_size);
    for value in [
        size_of::<BITMAPINFOHEADER>() as u32,
        picture.width,
        picture.height,
        PLANES | (BITS_PER_PIXEL << 16),
        BI_RGB,
        image_size as u32,
        0,
        0,
        0,
        0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    for line in picture.rows().rev() {
        let start = bytes.len();
        for pixel in line.as_chunks::<PIXEL_BYTES>().0 {
            bytes.extend(&pixel[..3]);
        }
        bytes.resize(start + row, 0);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmap_goes_from_the_bottom_with_padded_rows() {
        let picture = Picture::new(1, 2, vec![1, 2, 3, 0, 4, 5, 6, 0]);
        let bytes = bitmap(&picture);
        assert_eq!(bytes.len(), 48);
        assert_eq!(bytes[40..], [4, 5, 6, 0, 1, 2, 3, 0]);
    }
}

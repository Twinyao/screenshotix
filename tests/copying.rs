use std::ptr::{null, null_mut};

use screenshotix::codec;
use screenshotix::picture::Picture;
use screenshotix::session;
use screenshotix::settings::Format;
use screenshotix::win::wide;
use windows_sys::Win32::Foundation::GENERIC_ALL;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_DIB;
use windows_sys::Win32::System::StationsAndDesktops::{
    CreateDesktopW, CreateWindowStationW, SetProcessWindowStation, SetThreadDesktop,
};

const HEADER_SIZE: usize = 40;

fn use_separate_clipboard() {
    unsafe {
        let station = CreateWindowStationW(null(), 0, GENERIC_ALL, null());
        assert!(!station.is_null());
        assert_ne!(SetProcessWindowStation(station), 0);
        let name = wide("ScreenshotixCopyTest");
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desktop.is_null());
        assert_ne!(SetThreadDesktop(desktop), 0);
    }
}

fn copied(format: u32) -> Vec<u8> {
    unsafe {
        assert_ne!(OpenClipboard(null_mut()), 0);
        let memory = GetClipboardData(format);
        assert!(!memory.is_null());
        let start = GlobalLock(memory).cast::<u8>();
        let bytes = std::slice::from_raw_parts(start, GlobalSize(memory)).to_vec();
        GlobalUnlock(memory);
        CloseClipboard();
        bytes
    }
}

#[test]
fn copied_picture_can_be_pasted_as_png_and_as_bitmap() {
    use_separate_clipboard();
    let pixels = [[10, 20, 30, 255], [200, 100, 50, 255]];
    let picture = Picture::new(2, 1, pixels.concat());
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("copied.png");
    std::fs::write(&file, codec::encode(&picture, Format::Png).unwrap()).unwrap();

    session::copy_file(&file).unwrap();

    let png = copied(unsafe { RegisterClipboardFormatW(wide("PNG").as_ptr()) });
    std::fs::write(&file, png).unwrap();
    assert_eq!(codec::open(&file).unwrap(), picture);
    let bitmap = copied(u32::from(CF_DIB));
    assert_eq!(
        bitmap[HEADER_SIZE..HEADER_SIZE + 6],
        [10, 20, 30, 200, 100, 50]
    );
}

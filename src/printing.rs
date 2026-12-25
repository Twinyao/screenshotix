use std::io;

use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::Graphics::Gdi::{
    BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteDC, GetDeviceCaps, HALFTONE, HDC, HORZRES, LOGPIXELSX,
    LOGPIXELSY, SRCCOPY, SetStretchBltMode, StretchDIBits, VERTRES,
};
use windows_sys::Win32::Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows_sys::Win32::UI::Controls::Dialogs::{
    PD_HIDEPRINTTOFILE, PD_NOCURRENTPAGE, PD_NOPAGENUMS, PD_NOSELECTION, PD_RESULT_PRINT,
    PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGEXW, PrintDlgExW, START_PAGE_GENERAL,
};

use crate::NAME;
use crate::clipboard;
use crate::picture::Picture;
use crate::win::{USUAL_DPI, check, wide};

pub fn print(owner: HWND, picture: &Picture) -> io::Result<bool> {
    let mut dialog = PRINTDLGEXW {
        lStructSize: size_of::<PRINTDLGEXW>() as u32,
        hwndOwner: owner,
        Flags: PD_RETURNDC
            | PD_HIDEPRINTTOFILE
            | PD_NOPAGENUMS
            | PD_NOSELECTION
            | PD_NOCURRENTPAGE
            | PD_USEDEVMODECOPIESANDCOLLATE,
        nCopies: 1,
        nStartPage: START_PAGE_GENERAL,
        ..Default::default()
    };
    let status = unsafe { PrintDlgExW(&raw mut dialog) };
    if status < 0 {
        return Err(io::Error::from_raw_os_error(status));
    }
    let is_accepted = dialog.dwResultAction == PD_RESULT_PRINT;
    let result = if is_accepted {
        print_page(dialog.hDC, picture)
    } else {
        Ok(())
    };
    unsafe {
        DeleteDC(dialog.hDC);
        GlobalFree(dialog.hDevMode);
        GlobalFree(dialog.hDevNames);
    }
    result.map(|()| is_accepted)
}

fn print_page(printer: HDC, picture: &Picture) -> io::Result<()> {
    let measure = |index: u32| unsafe { GetDeviceCaps(printer, index as i32) } as f32;
    let (width, height) = placed(
        (picture.width as f32, picture.height as f32),
        (measure(HORZRES), measure(VERTRES)),
        (
            measure(LOGPIXELSX) / USUAL_DPI,
            measure(LOGPIXELSY) / USUAL_DPI,
        ),
    );
    let title = wide(NAME);
    let document = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: title.as_ptr(),
        ..Default::default()
    };
    let bitmap = clipboard::bitmap(picture);
    let pixels = &bitmap[size_of::<BITMAPINFOHEADER>()..];
    let is_printed = unsafe {
        StartDocW(printer, &raw const document) > 0
            && StartPage(printer) > 0
            && SetStretchBltMode(printer, HALFTONE) != 0
            && StretchDIBits(
                printer,
                0,
                0,
                width,
                height,
                0,
                0,
                picture.width as i32,
                picture.height as i32,
                pixels.as_ptr().cast(),
                bitmap.as_ptr().cast(),
                DIB_RGB_COLORS,
                SRCCOPY,
            ) != 0
            && EndPage(printer) > 0
            && EndDoc(printer) > 0
    };
    check(is_printed)
}

fn placed(picture: (f32, f32), page: (f32, f32), scale: (f32, f32)) -> (i32, i32) {
    let (width, height) = (picture.0 * scale.0, picture.1 * scale.1);
    let share = (page.0 / width).min(page.1 / height).min(1.0);
    ((width * share) as i32, (height * share) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_picture_keeps_its_size_and_a_big_one_fits() {
        let page = (4000.0, 6000.0);
        for (picture, scale, expected) in [
            ((96.0, 48.0), (2.0, 2.0), (192, 96)),
            ((96.0, 48.0), (4.0, 2.0), (384, 96)),
            ((8000.0, 2000.0), (2.0, 2.0), (4000, 1000)),
            ((8000.0, 2000.0), (4.0, 2.0), (4000, 500)),
        ] {
            assert_eq!(placed(picture, page, scale), expected);
        }
    }
}

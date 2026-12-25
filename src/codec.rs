use std::path::Path;
use std::ptr::{null, null_mut};

use windows::Win32::Foundation::{
    E_INVALIDARG, GENERIC_READ, WINCODEC_ERR_COMPONENTNOTFOUND, WINCODEC_ERR_UNKNOWNIMAGEFORMAT,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
    GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGR, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapFrameDecode, IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, GetHGlobalFromStream, PROPVARIANT,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STREAM_SEEK_CUR};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows_core::{HSTRING, PCWSTR, Result, w};

use crate::geometry::Area;
use crate::picture::{PIXEL_BYTES, Picture};
use crate::settings::Format;
use crate::win;

const JPG_ORIENTATION: PCWSTR = w!("/app1/ifd/{ushort=274}");
const MOST_PIXELS: u64 = (Picture::MAX_SIDE as u64).pow(2);

pub fn factory() -> Result<IWICImagingFactory> {
    win::start_com();
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

pub fn encode(picture: &Picture, format: Format) -> Result<Vec<u8>> {
    let container = match format {
        Format::Png => GUID_ContainerFormatPng,
        Format::Jpg => GUID_ContainerFormatJpeg,
    };
    let images = factory()?;
    unsafe {
        let source = images.CreateBitmapFromMemory(
            picture.width,
            picture.height,
            &GUID_WICPixelFormat32bppBGR,
            picture.row_bytes() as u32,
            &picture.pixels,
        )?;
        let stream = CreateStreamOnHGlobal(Default::default(), true)?;
        let encoder = images.CreateEncoder(&raw const container, null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&raw mut frame, null_mut())?;
        let frame = frame.ok_or(E_INVALIDARG)?;
        frame.Initialize(None)?;
        frame.SetSize(picture.width, picture.height)?;
        let mut pixels = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&raw mut pixels)?;
        frame.WriteSource(&source, null())?;
        frame.Commit()?;
        encoder.Commit()?;

        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_CUR, Some(&raw mut size))?;
        let memory = GetHGlobalFromStream(&stream)?;
        let start = GlobalLock(memory).cast::<u8>();
        let bytes = std::slice::from_raw_parts(start, size as usize).to_vec();
        let _ = GlobalUnlock(memory);
        Ok(bytes)
    }
}

pub fn open(file: &Path) -> Result<Picture> {
    let frame = first_frame(file)?;
    let (width, height) = frame_size(&frame)?;
    if u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err(E_INVALIDARG.into());
    }
    Ok(picture_on_white(&frame, width, height)?.upright(orientation(&frame)))
}

#[derive(Clone, Copy, Debug)]
pub struct Cover {
    pub width: u32,
    pub height: u32,
    pub max_height: u32,
}

impl Cover {
    pub fn scale(self, (width, height): (u32, u32)) -> f64 {
        (f64::from(self.width) / f64::from(width))
            .max(f64::from(self.height) / f64::from(height))
            .min(f64::from(self.max_height) / f64::from(height))
            .min(1.0)
    }
}

pub fn thumbnail(file: &Path, cover: Cover) -> Result<(Picture, (u32, u32))> {
    let frame = first_frame(file)?;
    let (width, height) = frame_size(&frame)?;
    let orientation = orientation(&frame);
    let size = if Picture::is_sideways(orientation) {
        (height, width)
    } else {
        (width, height)
    };
    let scale = cover.scale(size);
    let small_width = ((f64::from(width) * scale).round() as u32).max(1);
    let small_height = ((f64::from(height) * scale).round() as u32).max(1);
    let scaler = unsafe {
        let scaler = factory()?.CreateBitmapScaler()?;
        scaler.Initialize(
            &frame,
            small_width,
            small_height,
            WICBitmapInterpolationModeFant,
        )?;
        scaler
    };
    let picture = picture_on_white(&scaler, small_width, small_height)?.upright(orientation);
    let part = Area::sized(
        (picture.width.saturating_sub(cover.width) / 2) as f32,
        0.0,
        picture.width.min(cover.width) as f32,
        picture.height as f32,
    );
    Ok((picture.cropped(&part), size))
}

pub fn icon(file: &[u8], frame: u32) -> Result<(u32, Vec<u8>)> {
    unsafe {
        let images = factory()?;
        let stream = images.CreateStream()?;
        stream.InitializeFromMemory(file)?;
        let frame = images
            .CreateDecoderFromStream(&stream, null(), WICDecodeMetadataCacheOnDemand)?
            .GetFrame(frame)?;
        let (width, height) = frame_size(&frame)?;
        let pixels = bgra_pixels(&frame, width, height)?;
        Ok((width, with_red_first(pixels)))
    }
}

pub fn with_red_first(mut pixels: Vec<u8>) -> Vec<u8> {
    for pixel in pixels.as_chunks_mut::<PIXEL_BYTES>().0 {
        pixel.swap(0, 2);
    }
    pixels
}

fn first_frame(file: &Path) -> Result<IWICBitmapFrameDecode> {
    let images = factory()?;
    let name = HSTRING::from(file);
    let decoder = unsafe {
        images.CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
    };
    let decoder = decoder.map_err(|error| match error.code() {
        WINCODEC_ERR_COMPONENTNOTFOUND => WINCODEC_ERR_UNKNOWNIMAGEFORMAT.into(),
        _ => error,
    })?;
    unsafe { decoder.GetFrame(0) }
}

fn frame_size(frame: &IWICBitmapFrameDecode) -> Result<(u32, u32)> {
    let (mut width, mut height) = (0, 0);
    unsafe { frame.GetSize(&raw mut width, &raw mut height) }?;
    Ok((width, height))
}

fn orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    let mut value = PROPVARIANT::default();
    let result = unsafe {
        frame
            .GetMetadataQueryReader()
            .and_then(|details| details.GetMetadataByName(JPG_ORIENTATION, &raw mut value))
    };
    result
        .and_then(|()| u16::try_from(&value))
        .unwrap_or_default()
}

fn picture_on_white(source: &IWICBitmapSource, width: u32, height: u32) -> Result<Picture> {
    let mut pixels = bgra_pixels(source, width, height)?;
    for pixel in pixels.as_chunks_mut::<PIXEL_BYTES>().0 {
        let alpha = u16::from(pixel[3]);
        for value in &mut pixel[..3] {
            *value = ((u16::from(*value) * alpha + 255 * (255 - alpha)) / 255) as u8;
        }
    }
    Ok(Picture::new(width, height, pixels))
}

fn bgra_pixels(source: &IWICBitmapSource, width: u32, height: u32) -> Result<Vec<u8>> {
    let mut pixels = vec![0; width as usize * height as usize * PIXEL_BYTES];
    unsafe {
        let converter = factory()?.CreateFormatConverter()?;
        converter.Initialize(
            source,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        converter.CopyPixels(null(), width * PIXEL_BYTES as u32, &mut pixels)?;
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient() -> Picture {
        let pixels = (0..300 * 200)
            .flat_map(|index| [(index % 300 * 255 / 300) as u8, 80, (index / 300) as u8, 0])
            .collect();
        Picture::new(300, 200, pixels)
    }

    fn saved(name: &str, format: Format) -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(name);
        std::fs::write(&file, encode(&gradient(), format).unwrap()).unwrap();
        (folder, file)
    }

    #[test]
    fn png_keeps_every_pixel() {
        let (_folder, file) = saved("снимок.png", Format::Png);
        assert!(open(&file).unwrap() == gradient());
    }

    #[test]
    fn jpg_is_close_to_the_picture() {
        let (_folder, file) = saved("1.jpg", Format::Jpg);
        let opened = open(&file).unwrap();
        let [blue, green, red, _] = opened.pixel(150, 100).map(i32::from);
        assert!((blue - 127).abs() < 8 && (green - 80).abs() < 8 && (red - 100).abs() < 8);
    }

    #[test]
    fn photo_taken_sideways_is_turned_upright() {
        let (_folder, file) = saved("photo.jpg", Format::Jpg);
        let mut bytes = std::fs::read(&file).unwrap();
        let details = b"\xFF\xE1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        bytes.splice(2..2, *details);
        std::fs::write(&file, bytes).unwrap();
        let opened = open(&file).unwrap();
        assert_eq!((opened.width, opened.height), (200, 300));
        assert!(opened.pixel(100, 0)[0] < 10 && opened.pixel(100, 299)[0] > 245);
        let cover = Cover {
            width: 20,
            height: 30,
            max_height: 500,
        };
        let (small, size) = thumbnail(&file, cover).unwrap();
        assert_eq!(size, (200, 300));
        assert_eq!((small.width, small.height), (20, 30));
    }

    #[test]
    fn strange_file_has_an_unknown_format() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("1.png");
        std::fs::write(&file, "not a picture").unwrap();
        let error = open(&file).err().unwrap();
        assert_eq!(error.code(), WINCODEC_ERR_UNKNOWNIMAGEFORMAT);
    }

    #[test]
    fn thumbnail_covers_its_place() {
        let (_folder, file) = saved("1.png", Format::Png);
        for (width, height, max_height, expected) in [
            (60, 20, 500, (60, 40)),
            (60, 20, 30, (45, 30)),
            (30, 100, 500, (30, 100)),
            (900, 900, 900, (300, 200)),
        ] {
            let cover = Cover {
                width,
                height,
                max_height,
            };
            let (small, size) = thumbnail(&file, cover).unwrap();
            assert_eq!(size, (300, 200));
            assert_eq!((small.width, small.height), expected);
        }
    }
}

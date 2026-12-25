use eframe::egui::{ColorImage, Context, IconData, TextureHandle, TextureOptions};
use screenshotix::codec;

const FILE: &[u8] = include_bytes!("../assets/screenshotix.ico");
const SMALL: u32 = 4;
const LARGE: u32 = 5;

pub fn icon() -> Option<IconData> {
    let (side, rgba) = codec::icon(FILE, SMALL).ok()?;
    Some(IconData {
        rgba,
        width: side,
        height: side,
    })
}

pub fn texture(context: &Context) -> Option<TextureHandle> {
    let (side, pixels) = codec::icon(FILE, LARGE).ok()?;
    let image = ColorImage::from_rgba_unmultiplied([side as usize; 2], &pixels);
    Some(context.load_texture("logo", image, TextureOptions::LINEAR))
}

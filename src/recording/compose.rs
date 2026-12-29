mod fit;
pub(crate) mod shaders;
pub(crate) mod stage;
#[cfg(test)]
pub(crate) mod testing;

use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory,
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RTV_DIMENSION_TEXTURE2D, ID3D11Device, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows_core::{Error, Interface, Result};

use self::fit::{Fit, even_part};
use self::stage::{Stage, Surface, pixel_shader};
use crate::geometry::Bounds;
use crate::recording::capture::{Picture, SCREEN_LIGHT_NITS};
use crate::win::USUAL_DPI;

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const MOST_TARGETS: usize = 16;

pub struct Layer<'a> {
    pub version: u64,
    pub draw: &'a mut dyn FnMut(&ID2D1DeviceContext) -> Result<()>,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Constants {
    place: [i32; 2],
    extent: [i32; 2],
    last: [i32; 2],
    along: [i32; 2],
    ratio: f32,
    light: f32,
    unused: [f32; 6],
}

struct Shaders {
    join: ID3D11PixelShader,
    shrink: ID3D11PixelShader,
    luma: ID3D11PixelShader,
    chroma: ID3D11PixelShader,
}

struct Canvas {
    surface: Surface,
    bitmap: Option<ID2D1Bitmap1>,
}

struct Planes {
    texture: ID3D11Texture2D,
    luma: ID3D11RenderTargetView,
    chroma: ID3D11RenderTargetView,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Content {
    picture: u64,
    layer: Option<u64>,
}

pub struct Composer {
    device: ID3D11Device,
    stage: Stage,
    shaders: Shaders,
    output: (u32, u32),
    fit: Fit,
    canvas: Option<Canvas>,
    drawing: Option<ID2D1DeviceContext>,
    narrow: Option<Surface>,
    fitted: Option<Surface>,
    targets: Vec<Planes>,
    latest: Option<(Content, ID3D11Texture2D)>,
}

impl Composer {
    pub fn new(device: &ID3D11Device, start: (u32, u32), output: (u32, u32)) -> Result<Self> {
        let shaders = Shaders {
            join: pixel_shader(device, shaders::JOIN)?,
            shrink: pixel_shader(device, shaders::SHRINK)?,
            luma: pixel_shader(device, shaders::LUMA)?,
            chroma: pixel_shader(device, shaders::CHROMA)?,
        };
        Ok(Self {
            device: device.clone(),
            stage: Stage::new(device)?,
            shaders,
            output,
            fit: Fit::new(start, output),
            canvas: None,
            drawing: None,
            narrow: None,
            fitted: None,
            targets: Vec::new(),
            latest: None,
        })
    }

    pub fn compose(
        &mut self,
        picture: &Picture,
        layer: Option<Layer<'_>>,
        target: &ID3D11Texture2D,
    ) -> Result<()> {
        let content = Content {
            picture: picture.number,
            layer: layer.as_ref().map(|layer| layer.version),
        };
        match self.latest.take() {
            Some((shown, texture)) if shown == content => self.repeat(&texture, target),
            _ => self.draw(picture, layer, target)?,
        }
        self.latest = Some((content, target.clone()));
        Ok(())
    }

    fn repeat(&self, texture: &ID3D11Texture2D, target: &ID3D11Texture2D) {
        if texture != target {
            unsafe { self.stage.context.CopyResource(target, texture) };
        }
    }

    fn draw(
        &mut self,
        picture: &Picture,
        layer: Option<Layer<'_>>,
        target: &ID3D11Texture2D,
    ) -> Result<()> {
        let planes = self.planes_of(target)?;
        let _hold = self.stage.hold();
        let view = match picture.plain_view().filter(|_| layer.is_none()) {
            Some(view) => view.clone(),
            None => self.join(picture, layer)?,
        };
        let place = self.fit.place(picture.size);
        let view = self.scale(view, picture.size, &place)?;
        let (width, height) = (self.output.0 as i32, self.output.1 as i32);
        let constants = Constants {
            place: [place.x, place.y],
            extent: [place.width, place.height],
            last: [width - 1, height - 1],
            ..Default::default()
        };
        let planes = &self.targets[planes];
        for (shader, target, share) in [
            (&self.shaders.luma, &planes.luma, 1),
            (&self.shaders.chroma, &planes.chroma, 2),
        ] {
            let area = Bounds::sized(0, 0, width / share, height / share);
            self.stage
                .draw(shader, &constants, [Some(&view), None], target, &area);
        }
        Ok(())
    }

    fn join(
        &mut self,
        picture: &Picture,
        layer: Option<Layer<'_>>,
    ) -> Result<ID3D11ShaderResourceView> {
        let format = DXGI_FORMAT_B8G8R8A8_UNORM;
        let kept = self
            .canvas
            .take_if(|canvas| canvas.surface.has_room(format, picture.size));
        let canvas = match kept {
            Some(canvas) => canvas,
            None => Canvas {
                surface: Surface::new(&self.device, format, picture.size)?,
                bitmap: None,
            },
        };
        let canvas = self.canvas.insert(canvas);
        let target = &canvas.surface.target;
        unsafe { self.stage.context.ClearRenderTargetView(target, &BLACK) };
        for piece in &picture.pieces {
            let place = &piece.place;
            let constants = Constants {
                place: [place.x, place.y],
                light: piece.white.map_or(0.0, |white| SCREEN_LIGHT_NITS / white),
                ..Default::default()
            };
            let sources = [Some(&piece.view), None];
            self.stage
                .draw(&self.shaders.join, &constants, sources, target, place);
        }
        if let Some(layer) = layer {
            let context = match self.drawing.take() {
                Some(context) => context,
                None => drawing_context(&self.device)?,
            };
            canvas.draw(self.drawing.insert(context), layer)?;
        }
        Ok(canvas.surface.view.clone())
    }

    fn scale(
        &mut self,
        view: ID3D11ShaderResourceView,
        source: (u32, u32),
        place: &Bounds,
    ) -> Result<ID3D11ShaderResourceView> {
        let (width, height) = even_part(source);
        let (from, to) = (
            Bounds::sized(0, 0, width as i32, height as i32),
            Bounds::sized(0, 0, place.width, place.height),
        );
        if from == to || place.is_empty() {
            return Ok(view);
        }
        let constants = Constants {
            extent: [from.width, from.height],
            along: [1, 0],
            ratio: from.width as f32 / to.width as f32,
            ..Default::default()
        };
        let area = Bounds::sized(0, 0, to.width, from.height);
        let narrow = roomy(&self.device, &mut self.narrow, &area)?;
        let shader = &self.shaders.shrink;
        self.stage.draw(
            shader,
            &constants,
            [Some(&view), None],
            &narrow.target,
            &area,
        );
        let constants = Constants {
            extent: [to.width, from.height],
            along: [0, 1],
            ratio: from.height as f32 / to.height as f32,
            ..Default::default()
        };
        let sources = [Some(&narrow.view), None];
        let fitted = roomy(&self.device, &mut self.fitted, &to)?;
        self.stage
            .draw(shader, &constants, sources, &fitted.target, &to);
        Ok(fitted.view.clone())
    }

    fn planes_of(&mut self, texture: &ID3D11Texture2D) -> Result<usize> {
        let known = self
            .targets
            .iter()
            .position(|planes| planes.texture == *texture);
        if let Some(place) = known {
            return Ok(place);
        }
        let planes = Planes {
            texture: texture.clone(),
            luma: plane(&self.device, texture, DXGI_FORMAT_R8_UNORM)?,
            chroma: plane(&self.device, texture, DXGI_FORMAT_R8G8_UNORM)?,
        };
        if self.targets.len() == MOST_TARGETS {
            self.targets.remove(0);
        }
        self.targets.push(planes);
        Ok(self.targets.len() - 1)
    }
}

impl Canvas {
    fn draw(&mut self, context: &ID2D1DeviceContext, layer: Layer<'_>) -> Result<()> {
        let bitmap = match self.bitmap.take() {
            Some(bitmap) => bitmap,
            None => drawn_bitmap(context, &self.surface)?,
        };
        unsafe {
            context.SetTarget(&*self.bitmap.insert(bitmap));
            context.BeginDraw();
            let drawn = (layer.draw)(context);
            let result = context.EndDraw(None, None);
            context.SetTarget(None);
            drawn.and(result)
        }
    }
}

fn drawing_context(device: &ID3D11Device) -> Result<ID2D1DeviceContext> {
    let device: IDXGIDevice = device.cast()?;
    unsafe {
        let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        factory
            .CreateDevice(&device)?
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
    }
}

fn drawn_bitmap(context: &ID2D1DeviceContext, surface: &Surface) -> Result<ID2D1Bitmap1> {
    let properties = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: USUAL_DPI,
        dpiY: USUAL_DPI,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        ..Default::default()
    };
    let surface: IDXGISurface = surface.texture.cast()?;
    unsafe { context.CreateBitmapFromDxgiSurface(&surface, Some(&raw const properties)) }
}

fn roomy<'a>(
    device: &ID3D11Device,
    surface: &'a mut Option<Surface>,
    area: &Bounds,
) -> Result<&'a Surface> {
    let (format, size) = (
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        (area.width as u32, area.height as u32),
    );
    let kept = surface.take_if(|surface| surface.has_room(format, size));
    let found = match kept {
        Some(kept) => kept,
        None => Surface::new(device, format, size)?,
    };
    Ok(surface.insert(found))
}

fn plane(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Result<ID3D11RenderTargetView> {
    let details = D3D11_RENDER_TARGET_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    let mut view = None;
    unsafe {
        device.CreateRenderTargetView(texture, Some(&raw const details), Some(&raw mut view))
    }?;
    view.ok_or_else(Error::empty)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use windows::Win32::Foundation::E_FAIL;
    use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
    use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;

    use super::testing::{Planar, planar_target, read_planar, surface_with, warp_device};
    use super::*;
    use crate::recording::capture::Piece;

    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
    const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    const WHITE: [f32; 4] = [1.0; 4];
    const SDR: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
    const HDR: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

    const fn gray(value: f32) -> [f32; 4] {
        [value / 255.0, value / 255.0, value / 255.0, 1.0]
    }

    fn piece(
        device: &ID3D11Device,
        place: Bounds,
        white: Option<f32>,
        color: impl Fn(i32, i32) -> [f32; 4],
    ) -> Piece {
        let format = if white.is_some() { HDR } else { SDR };
        let size = (place.width as u32, place.height as u32);
        let pixels: Vec<[f32; 4]> = (0..place.width * place.height)
            .map(|index| color(index % place.width, index / place.width))
            .collect();
        Piece {
            view: surface_with(device, format, size, &pixels).view,
            place,
            white,
        }
    }

    fn plain(
        device: &ID3D11Device,
        size: (u32, u32),
        color: impl Fn(i32, i32) -> [f32; 4],
    ) -> Picture {
        let place = Bounds::sized(0, 0, size.0 as i32, size.1 as i32);
        Picture::new(size, vec![piece(device, place, None, color)])
    }

    fn composed(
        device: &ID3D11Device,
        start: (u32, u32),
        output: (u32, u32),
        picture: &Picture,
    ) -> Planar {
        let target = planar_target(device, output);
        let mut composer = Composer::new(device, start, output).unwrap();
        composer.compose(picture, None, &target).unwrap();
        read_planar(device, &target, output)
    }

    fn expected([red, green, blue, _]: [f32; 4]) -> (u8, [u8; 2]) {
        let [red, green, blue] = [red, green, blue].map(f64::from);
        let light = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        let color = |difference: f64| (128.0 + 224.0 * difference).round() as u8;
        (
            (16.0 + 219.0 * light).round() as u8,
            [
                color((blue - light) / 1.8556),
                color((red - light) / 1.5748),
            ],
        )
    }

    #[test]
    fn known_colors_get_their_exact_numbers() {
        let device = warp_device();
        for (color, luma, chroma) in [
            (WHITE, 235, [128, 128]),
            (gray(0.0), 16, [128, 128]),
            (gray(128.0), 126, [128, 128]),
            (gray(64.0), 71, [128, 128]),
            (gray(188.0), 177, [128, 128]),
            (RED, 63, [102, 240]),
            (GREEN, 173, [42, 26]),
            (BLUE, 32, [240, 118]),
        ] {
            assert_eq!(expected(color), (luma, chroma));
            let picture = plain(&device, (16, 8), |_, _| color);
            let shown = composed(&device, (16, 8), (16, 8), &picture);
            assert!(shown.luma.iter().all(|value| *value == luma), "{color:?}");
            assert!(shown.chroma.iter().all(|value| *value == chroma));
        }
    }

    #[test]
    fn every_pixel_keeps_its_place_and_the_odd_edge_is_cut() {
        let device = warp_device();
        let color = |x: i32, y: i32| gray((x * 8 + y * 15) as f32);
        for size in [(16, 8), (17, 9)] {
            let shown = composed(&device, size, (16, 8), &plain(&device, size, color));
            for y in 0..8 {
                for x in 0..16 {
                    assert_eq!(shown.luma_at(x, y), expected(color(x, y)).0, "{x} {y}");
                }
            }
        }
    }

    #[test]
    fn color_sample_lies_on_the_left_column_between_two_rows() {
        let device = warp_device();
        let mixed = |share: f32| [share, 0.0, 0.0, 1.0];
        for (edge, shares) in [(5, [1.0, 1.0, 0.75, 0.0]), (4, [1.0, 1.0, 0.25, 0.0])] {
            let picture = plain(&device, (8, 4), |x, _| mixed(f32::from(x < edge)));
            let shown = composed(&device, (8, 4), (8, 4), &picture);
            for (x, share) in (0..).zip(shares) {
                assert_eq!(shown.chroma_at(x, 1), expected(mixed(share)).1, "{edge}");
            }
        }
        let picture = plain(&device, (8, 4), |_, y| mixed(f32::from(y < 1)));
        let shown = composed(&device, (8, 4), (8, 4), &picture);
        assert_eq!(shown.chroma_at(2, 0), expected(mixed(0.5)).1);
        assert_eq!(shown.chroma_at(2, 1), expected(mixed(0.0)).1);
    }

    #[test]
    fn pieces_of_two_screens_are_joined_and_the_hole_stays_black() {
        let device = warp_device();
        let pieces = vec![
            piece(&device, Bounds::sized(0, 0, 5, 8), None, |_, _| GREEN),
            piece(&device, Bounds::sized(5, 3, 11, 5), Some(240.0), |_, _| {
                [1.5, 1.5, 1.5, 1.0]
            }),
        ];
        let shown = composed(&device, (16, 8), (16, 8), &Picture::new((16, 8), pieces));
        assert_eq!(shown.luma_at(4, 7), 173);
        assert_eq!(shown.luma_at(5, 2), 16);
        assert_eq!(shown.luma_at(5, 3), expected(gray(188.0)).0);
        assert_eq!(shown.luma_at(15, 7), expected(gray(188.0)).0);
    }

    #[test]
    fn bright_screen_keeps_usual_colors_and_softens_only_the_brightest() {
        let device = warp_device();
        let white = 200.0;
        let luma = |light: f32| {
            let light = light * white / SCREEN_LIGHT_NITS;
            let place = Bounds::sized(0, 0, 4, 4);
            let pieces = vec![piece(&device, place, Some(white), |_, _| {
                [light, light, light, 1.0]
            })];
            composed(&device, (4, 4), (4, 4), &Picture::new((4, 4), pieces)).luma_at(1, 1)
        };
        for value in [0.0_f32, 10.0, 64.0, 128.0, 188.0, 240.0] {
            let encoded = f64::from(value / 255.0);
            let linear = if encoded <= 0.040_45 {
                encoded / 12.92
            } else {
                ((encoded + 0.055) / 1.055).powf(2.4)
            };
            let expected = expected(gray(value)).0;
            assert!(luma(linear as f32).abs_diff(expected) <= 1, "{value}");
        }
        let steps = [0.8, 0.9, 1.0, 1.4, 50.0].map(luma);
        assert!(steps.is_sorted_by(|dark, light| dark < light), "{steps:?}");
        assert!(steps[2] >= 228 && steps[4] <= 235, "{steps:?}");
        assert_eq!(luma(-1.0), 16);
    }

    #[test]
    fn smaller_output_keeps_even_colors_and_mixes_stripes() {
        let device = warp_device();
        let even = plain(&device, (64, 36), |_, _| RED);
        let shown = composed(&device, (64, 36), (48, 26), &even);
        assert!(shown.luma.iter().all(|value| *value == 63));
        assert!(shown.chroma.iter().all(|value| *value == [102, 240]));
        let stripes = plain(&device, (64, 36), |x, _| {
            gray(f32::from(x % 2 != 0) * 255.0)
        });
        let shown = composed(&device, (64, 36), (16, 8), &stripes);
        let middle = expected(gray(127.5)).0;
        for x in 2..14 {
            assert!(shown.luma_at(x, 4).abs_diff(middle) <= 2);
        }
        let edge = plain(&device, (64, 36), |x, _| gray(f32::from(x >= 32) * 255.0));
        let shown = composed(&device, (64, 36), (32, 18), &edge);
        assert!(shown.luma_at(13, 9) <= 17 && shown.luma_at(18, 9) >= 234);
        assert!(shown.luma_at(15, 9) < 60 && shown.luma_at(16, 9) > 190);
    }

    #[test]
    fn window_of_another_size_stands_between_black_bars() {
        let device = warp_device();
        let small = plain(&device, (8, 4), |_, _| WHITE);
        let shown = composed(&device, (16, 8), (16, 8), &small);
        for y in 0..8 {
            for x in 0..16 {
                let is_inside = (4..12).contains(&x) && (2..6).contains(&y);
                assert_eq!(shown.luma_at(x, y), if is_inside { 235 } else { 16 });
            }
        }
        assert!(shown.chroma.iter().all(|value| *value == [128, 128]));
        let wide = plain(&device, (64, 8), |_, _| WHITE);
        let shown = composed(&device, (16, 8), (16, 8), &wide);
        assert_eq!(
            [2, 3, 4, 5].map(|y| shown.luma_at(8, y)),
            [16, 235, 235, 16]
        );
    }

    #[test]
    fn layer_is_mixed_over_the_picture_and_drawn_only_when_something_changed() {
        let device = warp_device();
        let picture = plain(&device, (16, 8), |_, _| WHITE);
        let mut composer = Composer::new(&device, (16, 8), (16, 8)).unwrap();
        let drawn = Cell::new(0);
        let mut draw = |context: &ID2D1DeviceContext| {
            drawn.set(drawn.get() + 1);
            let black = D2D1_COLOR_F {
                a: 0.5,
                ..Default::default()
            };
            let area = D2D_RECT_F {
                left: 3.0,
                top: 1.0,
                right: 7.0,
                bottom: 8.0,
            };
            unsafe {
                context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                let brush = context.CreateSolidColorBrush(&raw const black, None)?;
                context.FillRectangle(&raw const area, &brush);
            }
            Ok(())
        };
        let targets = [(); 3].map(|()| planar_target(&device, (16, 8)));
        for (version, target, count) in [(1, 0, 1), (1, 1, 1), (1, 1, 1), (2, 2, 2)] {
            let layer = Layer {
                version,
                draw: &mut draw,
            };
            let target = &targets[target];
            composer.compose(&picture, Some(layer), target).unwrap();
            assert_eq!(drawn.get(), count);
            let shown = read_planar(&device, target, (16, 8));
            let row = [2, 3, 6, 7].map(|x| shown.luma_at(x, 4));
            assert_eq!([row[0], row[3]], [235, 235]);
            assert!(row[1].abs_diff(126) <= 1 && row[2].abs_diff(126) <= 1);
        }
        composer.compose(&picture, None, &targets[0]).unwrap();
        let shown = read_planar(&device, &targets[0], (16, 8));
        assert!(shown.luma.iter().all(|value| *value == 235));
    }

    #[test]
    fn failed_layer_is_reported_and_the_next_picture_is_whole() {
        let device = warp_device();
        let picture = plain(&device, (16, 8), |_, _| WHITE);
        let target = planar_target(&device, (16, 8));
        let mut composer = Composer::new(&device, (16, 8), (16, 8)).unwrap();
        let layer = Layer {
            version: 1,
            draw: &mut |_| Err(Error::from_hresult(E_FAIL)),
        };
        assert!(composer.compose(&picture, Some(layer), &target).is_err());
        composer.compose(&picture, None, &target).unwrap();
        let shown = read_planar(&device, &target, (16, 8));
        assert!(shown.luma.iter().all(|value| *value == 235));
    }

    #[test]
    fn many_targets_and_growing_pictures_are_served() {
        let device = warp_device();
        let mut composer = Composer::new(&device, (300, 300), (16, 8)).unwrap();
        for side in [100, 300, 700, 200] {
            for _ in 0..MOST_TARGETS {
                let picture = plain(&device, (side, side), |_, _| GREEN);
                let target = planar_target(&device, (16, 8));
                composer.compose(&picture, None, &target).unwrap();
                let shown = read_planar(&device, &target, (16, 8));
                assert_eq!(shown.luma_at(8, 4), 173);
            }
        }
        assert_eq!(composer.targets.len(), MOST_TARGETS);
    }
}

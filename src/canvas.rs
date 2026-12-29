use std::ptr::null;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED,
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_CUSTOM, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap, ID2D1Device, ID2D1Factory,
    ID2D1Factory1, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_HIT_TEST_METRICS, DWRITE_TEXT_METRICS, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Imaging::{
    GUID_WICPixelFormat32bppPBGRA, IWICBitmap, WICBitmapCacheOnLoad,
};
use windows_core::{Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::codec;
use crate::color::Color;
use crate::geometry::{Area, Point, View};
use crate::picture::{PIXEL_BYTES, Picture};
use crate::win::{self, USUAL_DPI};

const ENDLESS: f32 = 100_000.0;
const DASHES: [f32; 2] = [4.0, 3.0];

pub struct Graphics {
    drawing: ID2D1Factory,
    writing: IDWriteFactory,
    round: ID2D1StrokeStyle,
    dashed: ID2D1StrokeStyle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub color: Color,
    pub opacity: f32,
}

impl From<Color> for Ink {
    fn from(color: Color) -> Self {
        Self {
            color,
            opacity: 1.0,
        }
    }
}

pub struct Label {
    layout: IDWriteTextLayout,
    pub width: f32,
    pub height: f32,
}

impl Graphics {
    pub fn new() -> Result<Self> {
        win::start_com();
        let drawing: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?;
        let writing = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }?;
        let style = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 1.0,
            ..Default::default()
        };
        let round = unsafe { drawing.CreateStrokeStyle(&raw const style, None) }?;
        let style = D2D1_STROKE_STYLE_PROPERTIES {
            miterLimit: 1.0,
            dashStyle: D2D1_DASH_STYLE_CUSTOM,
            ..Default::default()
        };
        let dashed = unsafe { drawing.CreateStrokeStyle(&raw const style, Some(&DASHES)) }?;
        Ok(Self {
            drawing,
            writing,
            round,
            dashed,
        })
    }

    pub fn window_canvas(&self, window: HWND, width: u32, height: u32) -> Result<Canvas<'_>> {
        let window = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: window,
            pixelSize: D2D_SIZE_U { width, height },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let properties = target_properties(D2D1_ALPHA_MODE_IGNORE);
        let target = unsafe {
            self.drawing
                .CreateHwndRenderTarget(&raw const properties, &raw const window)
        }?;
        Canvas::new(self, target.into())
    }

    pub fn draw_picture(
        &self,
        width: u32,
        height: u32,
        draw: impl FnOnce(&Canvas<'_>) -> Result<()>,
    ) -> Result<Picture> {
        let images = codec::factory()?;
        let bitmap: IWICBitmap = unsafe {
            images.CreateBitmap(
                width,
                height,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapCacheOnLoad,
            )
        }?;
        let properties = target_properties(D2D1_ALPHA_MODE_PREMULTIPLIED);
        let target = unsafe {
            self.drawing
                .CreateWicBitmapRenderTarget(&bitmap, &raw const properties)
        }?;
        let canvas = Canvas::new(self, target)?;
        canvas.begin();
        draw(&canvas)?;
        canvas.end()?;

        let mut pixels = vec![0; width as usize * height as usize * PIXEL_BYTES];
        unsafe { bitmap.CopyPixels(null(), width * PIXEL_BYTES as u32, &mut pixels) }?;
        Ok(Picture::new(width, height, pixels))
    }

    pub fn drawing_device(&self, device: &IDXGIDevice) -> Result<ID2D1Device> {
        let drawing: ID2D1Factory1 = self.drawing.cast()?;
        unsafe { drawing.CreateDevice(device) }
    }

    pub fn label(&self, text: &str, size: f32) -> Result<Label> {
        self.label_of_weight(text, size, DWRITE_FONT_WEIGHT_SEMI_BOLD)
    }

    pub fn regular_label(&self, text: &str, size: f32) -> Result<Label> {
        self.label_of_weight(text, size, DWRITE_FONT_WEIGHT_REGULAR)
    }

    fn label_of_weight(&self, text: &str, size: f32, weight: DWRITE_FONT_WEIGHT) -> Result<Label> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let layout = unsafe {
            let format = self.writing.CreateTextFormat(
                w!("Segoe UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("ru"),
            )?;
            let layout = self
                .writing
                .CreateTextLayout(&units, &format, ENDLESS, ENDLESS)?;
            layout.GetMetrics(&raw mut metrics)?;
            layout
        };
        Ok(Label {
            layout,
            width: metrics.widthIncludingTrailingWhitespace,
            height: metrics.height,
        })
    }

    fn figure(&self, lines: &[Vec<Point>]) -> Result<ID2D1PathGeometry> {
        unsafe {
            let geometry = self.drawing.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            for line in lines {
                let points: Vec<Vector2> = line.iter().copied().map(vector).collect();
                let Some((first, rest)) = points.split_first() else {
                    continue;
                };
                sink.BeginFigure(*first, D2D1_FIGURE_BEGIN_FILLED);
                if rest.is_empty() {
                    sink.AddLine(*first);
                }
                sink.AddLines(rest);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            Ok(geometry)
        }
    }
}

impl Label {
    pub fn caret(&self, text: &str, position: usize) -> Result<[Point; 2]> {
        let units = text[..position].encode_utf16().count() as u32;
        let (mut x, mut y) = (0.0, 0.0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            self.layout
                .HitTestTextPosition(units, false, &raw mut x, &raw mut y, &raw mut metrics)
        }?;
        Ok([Point::new(x, y), Point::new(x, y + metrics.height)])
    }
}

pub struct Canvas<'a> {
    pub graphics: &'a Graphics,
    target: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
}

impl<'a> Canvas<'a> {
    pub fn new(graphics: &'a Graphics, target: ID2D1RenderTarget) -> Result<Self> {
        let brush = unsafe {
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)
        }?;
        Ok(Self {
            graphics,
            target,
            brush,
        })
    }

    pub fn begin(&self) {
        unsafe { self.target.BeginDraw() };
        self.look_from(View::default());
    }

    pub fn end(&self) -> Result<()> {
        unsafe { self.target.EndDraw(None, None) }
    }

    pub fn look_from(&self, view: View) {
        let transform = Matrix3x2 {
            m11: view.scale,
            m12: 0.0,
            m21: 0.0,
            m22: view.scale,
            m31: view.offset.x,
            m32: view.offset.y,
        };
        unsafe { self.target.SetTransform(&raw const transform) };
    }

    pub fn clear(&self, color: Color) {
        unsafe { self.target.Clear(Some(&paint(color, 1.0))) };
    }

    pub fn erase(&self) {
        unsafe { self.target.Clear(None) };
    }

    pub fn bitmap(&self, picture: &Picture) -> Result<ID2D1Bitmap> {
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: pixel_format(D2D1_ALPHA_MODE_IGNORE),
            dpiX: USUAL_DPI,
            dpiY: USUAL_DPI,
        };
        let size = D2D_SIZE_U {
            width: picture.width,
            height: picture.height,
        };
        unsafe {
            self.target.CreateBitmap(
                size,
                Some(picture.pixels.as_ptr().cast()),
                picture.row_bytes() as u32,
                &raw const properties,
            )
        }
    }

    pub fn draw_bitmap(&self, bitmap: &ID2D1Bitmap, area: &Area) {
        let area = rectangle(area);
        unsafe {
            self.target.DrawBitmap(
                bitmap,
                Some(&raw const area),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }

    pub fn inside(&self, area: &Area, draw: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe {
            self.target
                .PushAxisAlignedClip(&rectangle(area), D2D1_ANTIALIAS_MODE_ALIASED);
        }
        let result = draw();
        unsafe { self.target.PopAxisAlignedClip() };
        result
    }

    pub fn fill(&self, area: &Area, radius: f32, ink: impl Into<Ink>) {
        let rounded = rounded(area, radius);
        let brush = self.brush(ink.into());
        unsafe { self.target.FillRoundedRectangle(&raw const rounded, brush) };
    }

    pub fn outline(&self, area: &Area, radius: f32, width: f32, ink: impl Into<Ink>) {
        let rounded = rounded(area, radius);
        let brush = self.brush(ink.into());
        unsafe {
            self.target.DrawRoundedRectangle(
                &raw const rounded,
                brush,
                width,
                &self.graphics.round,
            );
        }
    }

    pub fn outline_dashed(&self, area: &Area, width: f32, ink: impl Into<Ink>) {
        let brush = self.brush(ink.into());
        unsafe {
            self.target
                .DrawRectangle(&rectangle(area), brush, width, &self.graphics.dashed);
        }
    }

    pub fn fill_gradient(
        &self,
        area: &Area,
        radius: f32,
        (from, to): (Point, Point),
        inks: &[Ink],
    ) -> Result<()> {
        let last = (inks.len() - 1) as f32;
        let stops: Vec<D2D1_GRADIENT_STOP> = inks
            .iter()
            .enumerate()
            .map(|(index, ink)| D2D1_GRADIENT_STOP {
                position: index as f32 / last,
                color: paint(ink.color, ink.opacity),
            })
            .collect();
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: vector(from),
            endPoint: vector(to),
        };
        let rounded = rounded(area, radius);
        unsafe {
            let stops = self.target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let brush = self
                .target
                .CreateLinearGradientBrush(&raw const line, None, &stops)?;
            self.target.FillRoundedRectangle(&raw const rounded, &brush);
        }
        Ok(())
    }

    pub fn fill_oval(&self, area: &Area, ink: impl Into<Ink>) {
        let brush = self.brush(ink.into());
        unsafe { self.target.FillEllipse(&ellipse(area), brush) };
    }

    pub fn outline_oval(&self, area: &Area, width: f32, ink: impl Into<Ink>) {
        let brush = self.brush(ink.into());
        unsafe {
            self.target
                .DrawEllipse(&ellipse(area), brush, width, &self.graphics.round);
        }
    }

    pub fn stroke(&self, lines: &[Vec<Point>], width: f32, ink: impl Into<Ink>) -> Result<()> {
        let figure = self.graphics.figure(lines)?;
        let brush = self.brush(ink.into());
        unsafe {
            self.target
                .DrawGeometry(&figure, brush, width, &self.graphics.round);
        }
        Ok(())
    }

    pub fn fill_figure(&self, corners: Vec<Point>, ink: impl Into<Ink>) -> Result<()> {
        let figure = self.graphics.figure(&[corners])?;
        let brush = self.brush(ink.into());
        unsafe { self.target.FillGeometry(&figure, brush, None) };
        Ok(())
    }

    pub fn write(&self, label: &Label, at: Point, ink: impl Into<Ink>) {
        let brush = self.brush(ink.into());
        unsafe {
            self.target.DrawTextLayout(
                vector(at),
                &label.layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
    }

    fn brush(&self, ink: Ink) -> &ID2D1SolidColorBrush {
        unsafe {
            self.brush.SetColor(&paint(ink.color, ink.opacity));
        }
        &self.brush
    }
}

fn target_properties(alpha: D2D1_ALPHA_MODE) -> D2D1_RENDER_TARGET_PROPERTIES {
    D2D1_RENDER_TARGET_PROPERTIES {
        pixelFormat: pixel_format(alpha),
        dpiX: USUAL_DPI,
        dpiY: USUAL_DPI,
        ..Default::default()
    }
}

const fn pixel_format(alpha: D2D1_ALPHA_MODE) -> D2D1_PIXEL_FORMAT {
    D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: alpha,
    }
}

fn paint(color: Color, opacity: f32) -> D2D1_COLOR_F {
    let [r, g, b] = color.channels().map(|value| f32::from(value) / 255.0);
    D2D1_COLOR_F {
        r,
        g,
        b,
        a: opacity,
    }
}

const fn vector(point: Point) -> Vector2 {
    Vector2 {
        x: point.x,
        y: point.y,
    }
}

const fn rectangle(area: &Area) -> D2D_RECT_F {
    D2D_RECT_F {
        left: area.left,
        top: area.top,
        right: area.right,
        bottom: area.bottom,
    }
}

const fn rounded(area: &Area, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rectangle(area),
        radiusX: radius,
        radiusY: radius,
    }
}

const fn ellipse(area: &Area) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: vector(area.center()),
        radiusX: area.width() / 2.0,
        radiusY: area.height() / 2.0,
    }
}

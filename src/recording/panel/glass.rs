use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, ID2D1Device, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, ID3D11Device};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIDevice,
    IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};
use windows_core::{Interface, Result};
use windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_NOREDIRECTIONBITMAP;

use super::board::Placed;
use super::drawing;
use super::panes::Pane;
use super::region;
use super::veil::Veil;
use crate::canvas::{Canvas, Graphics};
use crate::geometry::{Area, Point};
use crate::recording::gpu::create_device;
use crate::recording::plan::Extent;
use crate::win::USUAL_DPI;

const BUFFERS: u32 = 2;

pub struct Devices<'a> {
    graphics: &'a Graphics,
    device: ID3D11Device,
    factory: IDXGIFactory2,
    drawing: ID2D1Device,
    composition: IDCompositionDevice,
}

impl<'a> Devices<'a> {
    pub fn new(graphics: &'a Graphics) -> Result<Self> {
        let device = new_device()?;
        let link: IDXGIDevice = device.cast()?;
        let adapter: IDXGIAdapter = unsafe { link.GetAdapter() }?;
        Ok(Self {
            graphics,
            factory: unsafe { adapter.GetParent() }?,
            drawing: graphics.drawing_device(&link)?,
            composition: unsafe { DCompositionCreateDevice(&link) }?,
            device,
        })
    }
}

fn new_device() -> Result<ID3D11Device> {
    let create = |kind| create_device(None, kind, D3D11_CREATE_DEVICE_BGRA_SUPPORT);
    let (device, _) = create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
    Ok(device)
}

pub struct Glass<'a> {
    canvas: Canvas<'a>,
    context: ID2D1DeviceContext,
    chain: IDXGISwapChain1,
    _content: (IDCompositionTarget, IDCompositionVisual),
    size: Extent,
    pub pane: Pane,
}

impl<'a> Glass<'a> {
    pub fn new(devices: &Devices<'a>, area: &Area) -> Result<Self> {
        let pane = Pane::new(WS_EX_NOREDIRECTIONBITMAP, &region::bounds(area))?;
        let size = region::extent(area);
        let details = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.width,
            Height: size.height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: BUFFERS,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            ..Default::default()
        };
        let Devices {
            device,
            composition,
            ..
        } = devices;
        unsafe {
            let chain =
                devices
                    .factory
                    .CreateSwapChainForComposition(device, &raw const details, None)?;
            let target = composition.CreateTargetForHwnd(HWND(pane.window), true)?;
            let visual = composition.CreateVisual()?;
            visual.SetContent(&chain)?;
            target.SetRoot(&visual)?;
            composition.Commit()?;
            let context = devices
                .drawing
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let glass = Self {
                canvas: Canvas::new(devices.graphics, context.cast()?)?,
                context,
                chain,
                _content: (target, visual),
                size,
                pane,
            };
            glass.take_buffer()?;
            Ok(glass)
        }
    }

    pub fn place(&mut self, area: &Area) -> Result<()> {
        let size = region::extent(area);
        if size != self.size {
            unsafe {
                self.context.SetTarget(None);
                let flags = DXGI_SWAP_CHAIN_FLAG::default();
                self.chain.ResizeBuffers(
                    BUFFERS,
                    size.width,
                    size.height,
                    DXGI_FORMAT_UNKNOWN,
                    flags,
                )?;
            }
            self.size = size;
            self.take_buffer()?;
        }
        self.pane.place(&region::bounds(area));
        Ok(())
    }

    fn take_buffer(&self) -> Result<()> {
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: USUAL_DPI,
            dpiY: USUAL_DPI,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        unsafe {
            let surface: IDXGISurface = self.chain.GetBuffer(0)?;
            let bitmap = self
                .context
                .CreateBitmapFromDxgiSurface(&surface, Some(&raw const properties))?;
            self.context.SetTarget(&bitmap);
        }
        Ok(())
    }

    pub fn draw(&self, area: &Area, veil: Option<&Veil>, sheets: &[Placed]) -> Result<()> {
        self.canvas.begin();
        self.canvas.erase();
        let origin = Point::new(area.left, area.top);
        let drawn = drawing::draw(&self.canvas, origin, area, veil, sheets);
        self.canvas.end().and(drawn)?;
        unsafe { self.chain.Present(0, DXGI_PRESENT::default()) }.ok()
    }
}

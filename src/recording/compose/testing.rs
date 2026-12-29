use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC,
};

use super::stage::Surface;
use crate::recording::gpu::create_device;

pub fn warp_device() -> ID3D11Device {
    thread_local! {
        static DEVICE: ID3D11Device =
            create_device(None, D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT).unwrap().0;
    }
    DEVICE.with(ID3D11Device::clone)
}

pub fn surface_with(
    device: &ID3D11Device,
    format: DXGI_FORMAT,
    (width, height): (u32, u32),
    pixels: &[[f32; 4]],
) -> Surface {
    let surface = Surface::new(device, format, (width, height)).unwrap();
    let bytes: Vec<u8> = pixels
        .iter()
        .flat_map(|[red, green, blue, alpha]| {
            if format == DXGI_FORMAT_B8G8R8A8_UNORM {
                [blue, green, red, alpha]
                    .map(|value| (value * 255.0).round() as u8)
                    .to_vec()
            } else {
                [red, green, blue, alpha]
                    .map(|value| half_from(*value).to_le_bytes())
                    .concat()
            }
        })
        .collect();
    let area = D3D11_BOX {
        right: width,
        bottom: height,
        back: 1,
        ..Default::default()
    };
    let row = bytes.len() as u32 / height;
    unsafe {
        context_of(device).UpdateSubresource(
            &surface.texture,
            0,
            Some(&raw const area),
            bytes.as_ptr().cast(),
            row,
            0,
        );
    }
    surface
}

pub fn pixels_of(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
    format: DXGI_FORMAT,
    (width, height): (u32, u32),
) -> Vec<[f32; 4]> {
    let rows = read(device, texture);
    let rows = rows.iter().take(height as usize);
    if format == DXGI_FORMAT_B8G8R8A8_UNORM {
        return rows
            .flat_map(|row| &row.as_chunks::<4>().0[..width as usize])
            .map(|pixel| pixel.map(|value| f32::from(value) / 255.0))
            .map(|[blue, green, red, alpha]| [red, green, blue, alpha])
            .collect();
    }
    rows.flat_map(|row| &row.as_chunks::<2>().0.as_chunks::<4>().0[..width as usize])
        .map(|pixel| pixel.map(|half| half_into(u16::from_le_bytes(half))))
        .collect()
}

pub struct Planar {
    width: usize,
    pub luma: Vec<u8>,
    pub chroma: Vec<[u8; 2]>,
}

impl Planar {
    pub fn luma_at(&self, x: i32, y: i32) -> u8 {
        self.luma[y as usize * self.width + x as usize]
    }

    pub fn chroma_at(&self, x: i32, y: i32) -> [u8; 2] {
        self.chroma[y as usize * self.width / 2 + x as usize]
    }
}

pub fn planar_target(device: &ID3D11Device, (width, height): (u32, u32)) -> ID3D11Texture2D {
    let details = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        ..Default::default()
    };
    create(device, &details)
}

pub fn read_planar(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
    (width, height): (u32, u32),
) -> Planar {
    let rows = read(device, texture);
    let (luma, chroma) = rows.split_at(height as usize);
    let width = width as usize;
    Planar {
        width,
        luma: luma.iter().flat_map(|row| &row[..width]).copied().collect(),
        chroma: chroma
            .iter()
            .flat_map(|row| row[..width].as_chunks().0)
            .copied()
            .collect(),
    }
}

fn read(device: &ID3D11Device, texture: &ID3D11Texture2D) -> Vec<Vec<u8>> {
    let mut details = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&raw mut details) };
    details.Usage = D3D11_USAGE_STAGING;
    details.BindFlags = 0;
    details.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let copy = create(device, &details);
    let count = match details.Format {
        DXGI_FORMAT_NV12 => details.Height * 3 / 2,
        _ => details.Height,
    };
    let context = context_of(device);
    let mut content = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context.CopyResource(&copy, texture);
        context
            .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&raw mut content))
            .unwrap();
        let pitch = content.RowPitch as usize;
        let rows = (0..count as usize)
            .map(|row| {
                let start = content.pData.cast::<u8>().add(row * pitch);
                std::slice::from_raw_parts(start, pitch).to_vec()
            })
            .collect();
        context.Unmap(&copy, 0);
        rows
    }
}

fn create(device: &ID3D11Device, details: &D3D11_TEXTURE2D_DESC) -> ID3D11Texture2D {
    let mut texture = None;
    unsafe { device.CreateTexture2D(details, None, Some(&raw mut texture)) }.unwrap();
    texture.unwrap()
}

fn context_of(device: &ID3D11Device) -> ID3D11DeviceContext {
    unsafe { device.GetImmediateContext() }.unwrap()
}

fn half_from(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = (bits >> 16) as u16 & 0x8000;
    let exponent = (bits >> 23 & 0xFF) as i32 - 112;
    if exponent <= 0 {
        return sign | (value.abs() * 16_777_216.0).round() as u16;
    }
    let rounded = ((exponent as u32) << 10) + (bits >> 12 & 0x7FF).div_ceil(2);
    sign | rounded as u16
}

fn half_into(half: u16) -> f32 {
    let sign = if half & 0x8000 == 0 { 1.0 } else { -1.0 };
    let (exponent, rest) = (i32::from(half >> 10 & 31), f32::from(half & 1023));
    let value = match exponent {
        0 => rest / 16_777_216.0,
        _ => (1.0 + rest / 1024.0) * 2.0_f32.powi(exponent - 15),
    };
    sign * value
}

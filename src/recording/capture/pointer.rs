use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_IMMUTABLE, ID3D11Device, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_OUTDUPL_POINTER_SHAPE_INFO, DXGI_OUTDUPL_POINTER_SHAPE_TYPE,
    DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR,
    DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME,
};
use windows_core::{Error, Result};

use crate::picture::PIXEL_BYTES;

const KEPT: u8 = u8::MAX;

#[derive(Debug, PartialEq, Eq)]
pub struct Shape {
    size: (u32, u32),
    is_inverting: bool,
    pixels: Vec<[u8; PIXEL_BYTES]>,
}

impl Shape {
    pub fn new(info: &DXGI_OUTDUPL_POINTER_SHAPE_INFO, bytes: &[u8]) -> Option<Self> {
        match DXGI_OUTDUPL_POINTER_SHAPE_TYPE(info.Type as i32) {
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME => Self::from_masks(info, bytes),
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR => Self::from_colors(info, bytes, false),
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR => Self::from_colors(info, bytes, true),
            _ => None,
        }
    }

    fn from_masks(info: &DXGI_OUTDUPL_POINTER_SHAPE_INFO, bytes: &[u8]) -> Option<Self> {
        let (width, height) = (info.Width as usize, info.Height as usize / 2);
        let pitch = info.Pitch as usize;
        let is_set = |x: usize, y: usize| {
            let byte = bytes.get(y * pitch + x / 8)?;
            Some(byte << (x % 8) & 0x80 != 0)
        };
        let pixels = (0..width * height)
            .map(|index| {
                let (x, y) = (index % width, index / width);
                let ink = if is_set(x, y + height)? { u8::MAX } else { 0 };
                let kept = if is_set(x, y)? { KEPT } else { 0 };
                Some([ink, ink, ink, kept])
            })
            .collect::<Option<_>>()?;
        Self::made((width, height), true, pixels)
    }

    fn from_colors(
        info: &DXGI_OUTDUPL_POINTER_SHAPE_INFO,
        bytes: &[u8],
        is_inverting: bool,
    ) -> Option<Self> {
        let (width, height) = (info.Width as usize, info.Height as usize);
        let rows = (0..height).map(|y| {
            let start = y * info.Pitch as usize;
            bytes.get(start..start + width * PIXEL_BYTES)
        });
        let mut pixels = rows
            .collect::<Option<Vec<_>>>()?
            .concat()
            .as_chunks()
            .0
            .to_vec();
        if !is_inverting {
            pixels.iter_mut().for_each(multiply_by_alpha);
        }
        Self::made((width, height), is_inverting, pixels)
    }

    fn made(
        (width, height): (usize, usize),
        is_inverting: bool,
        pixels: Vec<[u8; PIXEL_BYTES]>,
    ) -> Option<Self> {
        (!pixels.is_empty()).then_some(Self {
            size: (width as u32, height as u32),
            is_inverting,
            pixels,
        })
    }

    pub fn upload(&self, device: &ID3D11Device) -> Result<Pointer> {
        let details = D3D11_TEXTURE2D_DESC {
            Width: self.size.0,
            Height: self.size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let content = D3D11_SUBRESOURCE_DATA {
            pSysMem: self.pixels.as_ptr().cast(),
            SysMemPitch: self.size.0 * PIXEL_BYTES as u32,
            SysMemSlicePitch: 0,
        };
        let (mut texture, mut view) = (None, None);
        unsafe {
            device.CreateTexture2D(
                &raw const details,
                Some(&raw const content),
                Some(&raw mut texture),
            )?;
            let texture = texture.ok_or_else(Error::empty)?;
            device.CreateShaderResourceView(&texture, None, Some(&raw mut view))?;
        }
        Ok(Pointer {
            view: view.ok_or_else(Error::empty)?,
            size: self.size,
            is_inverting: self.is_inverting,
        })
    }
}

fn multiply_by_alpha([blue, green, red, alpha]: &mut [u8; PIXEL_BYTES]) {
    for value in [blue, green, red] {
        *value = ((u16::from(*value) * u16::from(*alpha) + 127) / 255) as u8;
    }
}

pub struct Pointer {
    pub view: ID3D11ShaderResourceView,
    pub size: (u32, u32),
    pub is_inverting: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(
        kind: DXGI_OUTDUPL_POINTER_SHAPE_TYPE,
        (width, height): (u32, u32),
        pitch: u32,
    ) -> DXGI_OUTDUPL_POINTER_SHAPE_INFO {
        DXGI_OUTDUPL_POINTER_SHAPE_INFO {
            Type: kind.0 as u32,
            Width: width,
            Height: height,
            Pitch: pitch,
            ..Default::default()
        }
    }

    #[test]
    fn two_masks_become_one_picture() {
        let masks = info(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME, (2, 4), 2);
        let bytes = [0b1000_0000, 9, 0b0100_0000, 9, 0b1000_0000, 9, 0, 9];
        let shape = Shape::new(&masks, &bytes).unwrap();
        assert_eq!(shape.size, (2, 2));
        assert!(shape.is_inverting);
        let (white, black) = ([255, 255, 255, 255], [0, 0, 0, 0]);
        assert_eq!(shape.pixels, [white, black, black, [0, 0, 0, 255]]);
    }

    #[test]
    fn padding_of_color_rows_is_left_out() {
        for (kind, is_inverting) in [
            (DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR, false),
            (DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR, true),
        ] {
            let bytes = [1, 2, 3, 255, 0, 0, 0, 0, 5, 6, 7, 255, 0, 0, 0, 0];
            let shape = Shape::new(&info(kind, (1, 2), 8), &bytes).unwrap();
            assert_eq!(shape.is_inverting, is_inverting);
            assert_eq!(shape.pixels, [[1, 2, 3, 255], [5, 6, 7, 255]]);
        }
    }

    #[test]
    fn soft_edge_of_a_color_pointer_is_multiplied_by_its_alpha() {
        let given = [[255, 100, 0, 51], [50, 0, 25, 51], [9, 9, 9, 255]];
        let kind = info(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR, (3, 1), 12);
        let shape = Shape::new(&kind, &given.concat()).unwrap();
        assert_eq!(
            shape.pixels,
            [[51, 20, 0, 51], [10, 0, 5, 51], [9, 9, 9, 255]]
        );
    }

    #[test]
    fn broken_shape_is_left_out() {
        let short = info(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR, (32, 32), 128);
        assert_eq!(Shape::new(&short, &[0; 100]), None);
        let empty = info(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME, (0, 1), 4);
        assert_eq!(Shape::new(&empty, &[0; 100]), None);
        assert_eq!(
            Shape::new(&DXGI_OUTDUPL_POINTER_SHAPE_INFO::default(), &[]),
            None
        );
    }
}

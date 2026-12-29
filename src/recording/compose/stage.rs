use std::ptr::from_ref;

use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BUFFER_DESC, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11Buffer,
    ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows_core::{Error, Interface, Result};

use crate::geometry::Bounds;
use crate::recording::compose::shaders;

const CONSTANTS_BYTES: usize = 64;
const MOST_SOURCES: usize = 2;
const ROOM_STEP: u32 = 256;

pub struct Surface {
    pub texture: ID3D11Texture2D,
    pub view: ID3D11ShaderResourceView,
    pub target: ID3D11RenderTargetView,
    format: DXGI_FORMAT,
    room: (u32, u32),
}

impl Surface {
    pub fn new(
        device: &ID3D11Device,
        format: DXGI_FORMAT,
        (width, height): (u32, u32),
    ) -> Result<Self> {
        let room = (
            width.max(1).next_multiple_of(ROOM_STEP),
            height.max(1).next_multiple_of(ROOM_STEP),
        );
        let details = D3D11_TEXTURE2D_DESC {
            Width: room.0,
            Height: room.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let (mut texture, mut view, mut target) = (None, None, None);
        unsafe {
            device.CreateTexture2D(&raw const details, None, Some(&raw mut texture))?;
            let texture = texture.as_ref().ok_or_else(Error::empty)?;
            device.CreateShaderResourceView(texture, None, Some(&raw mut view))?;
            device.CreateRenderTargetView(texture, None, Some(&raw mut target))?;
        }
        Ok(Self {
            texture: texture.ok_or_else(Error::empty)?,
            view: view.ok_or_else(Error::empty)?,
            target: target.ok_or_else(Error::empty)?,
            format,
            room,
        })
    }

    pub fn has_room(&self, format: DXGI_FORMAT, (width, height): (u32, u32)) -> bool {
        self.format == format && self.room.0 >= width && self.room.1 >= height
    }
}

pub struct Stage {
    pub context: ID3D11DeviceContext,
    protection: ID3D11Multithread,
    corners: ID3D11VertexShader,
    constants: ID3D11Buffer,
}

pub fn protected_context(
    device: &ID3D11Device,
) -> Result<(ID3D11DeviceContext, ID3D11Multithread)> {
    let context = unsafe { device.GetImmediateContext() }?;
    let protection: ID3D11Multithread = context.cast()?;
    let _ = unsafe { protection.SetMultithreadProtected(true) };
    Ok((context, protection))
}

impl Stage {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let (context, protection) = protected_context(device)?;
        let details = D3D11_BUFFER_DESC {
            ByteWidth: CONSTANTS_BYTES as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let (mut corners, mut constants) = (None, None);
        unsafe {
            device.CreateVertexShader(shaders::CORNER, None, Some(&raw mut corners))?;
            device.CreateBuffer(&raw const details, None, Some(&raw mut constants))?;
        }
        Ok(Self {
            context,
            protection,
            corners: corners.ok_or_else(Error::empty)?,
            constants: constants.ok_or_else(Error::empty)?,
        })
    }

    pub fn hold(&self) -> Hold {
        unsafe { self.protection.Enter() };
        Hold(self.protection.clone())
    }

    pub fn draw<Constants: Copy>(
        &self,
        shader: &ID3D11PixelShader,
        constants: &Constants,
        sources: [Option<&ID3D11ShaderResourceView>; MOST_SOURCES],
        target: &ID3D11RenderTargetView,
        area: &Bounds,
    ) {
        const { assert!(size_of::<Constants>() == CONSTANTS_BYTES) };
        let view = D3D11_VIEWPORT {
            TopLeftX: area.x as f32,
            TopLeftY: area.y as f32,
            Width: area.width as f32,
            Height: area.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let context = &self.context;
        let constants = from_ref(constants).cast();
        let _hold = self.hold();
        unsafe {
            context.UpdateSubresource(&self.constants, 0, None, constants, 0, 0);
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.corners, None);
            context.RSSetState(None);
            context.RSSetViewports(Some(&[view]));
            context.PSSetShader(shader, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.OMSetBlendState(None, None, u32::MAX);
            context.OMSetDepthStencilState(None, 0);
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.PSSetShaderResources(0, Some(&sources.map(Option::<&_>::cloned)));
            context.Draw(3, 0);
            context.PSSetShaderResources(0, Some(&[const { None }; MOST_SOURCES]));
            context.OMSetRenderTargets(None, None);
        }
    }
}

pub struct Hold(ID3D11Multithread);

impl Drop for Hold {
    fn drop(&mut self) {
        unsafe { self.0.Leave() };
    }
}

pub fn pixel_shader(device: &ID3D11Device, code: &[u8]) -> Result<ID3D11PixelShader> {
    let mut shader = None;
    unsafe { device.CreatePixelShader(code, None, Some(&raw mut shader)) }?;
    shader.ok_or_else(Error::empty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::compose::testing::warp_device;

    #[test]
    fn context_shared_by_two_threads_is_protected() {
        let (_, protection) = protected_context(&warp_device()).unwrap();
        assert!(unsafe { protection.GetMultithreadProtected() }.as_bool());
    }
}

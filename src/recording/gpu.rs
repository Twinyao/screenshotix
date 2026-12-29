use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_FLAG, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_FLAG,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_NOT_FOUND, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice,
    IDXGIFactory1, IDXGIOutput,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows_core::{Error, Interface, Result};

use crate::settings::video::Maker;

const MAKERS: [(u32, Maker); 3] = [
    (0x10DE, Maker::Nvidia),
    (0x1002, Maker::Amd),
    (0x8086, Maker::Intel),
];

#[derive(Clone, Debug)]
pub struct Adapter {
    pub vendor: u32,
    pub maker: Option<Maker>,
    pub luid: LUID,
    pub driver: String,
    inner: IDXGIAdapter1,
}

impl Adapter {
    fn new(inner: IDXGIAdapter1) -> Result<Self> {
        let details = unsafe { inner.GetDesc1() }?;
        let driver = unsafe { inner.CheckInterfaceSupport(&IDXGIDevice::IID) }.unwrap_or_default();
        Ok(Self {
            vendor: details.VendorId,
            maker: maker_of(details.VendorId),
            luid: details.AdapterLuid,
            driver: version_text(driver),
            inner,
        })
    }

    fn has_monitor(&self, monitor: HMONITOR) -> bool {
        output_of(&self.inner, monitor).is_some()
    }
}

pub fn adapters() -> Result<Vec<Adapter>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;
    (0..)
        .map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
        .map(Adapter::new)
        .collect()
}

pub fn adapter_of(monitor: isize) -> Result<Adapter> {
    let monitor = HMONITOR(monitor as *mut _);
    let mut adapters = adapters()?;
    let place = adapters
        .iter()
        .position(|adapter| adapter.has_monitor(monitor))
        .unwrap_or_default();
    if adapters.is_empty() {
        return Err(DXGI_ERROR_NOT_FOUND.into());
    }
    Ok(adapters.swap_remove(place))
}

pub fn output_of(adapter: &IDXGIAdapter1, monitor: HMONITOR) -> Option<IDXGIOutput> {
    (0..)
        .map_while(|index| unsafe { adapter.EnumOutputs(index) }.ok())
        .find(|output| unsafe { output.GetDesc() }.is_ok_and(|details| details.Monitor == monitor))
}

fn maker_of(vendor: u32) -> Option<Maker> {
    MAKERS
        .into_iter()
        .find(|(known, _)| *known == vendor)
        .map(|(_, maker)| maker)
}

fn version_text(version: i64) -> String {
    [48, 32, 16, 0]
        .map(|shift| ((version >> shift) as u16).to_string())
        .join(".")
}

#[derive(Clone, Debug)]
pub struct Device {
    pub adapter: Adapter,
    pub graphics: ID3D11Device,
    pub context: ID3D11DeviceContext,
}

impl Device {
    pub fn new(adapter: &Adapter) -> Result<Self> {
        let usual = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        let create = |flags| create_device(Some(&adapter.inner), D3D_DRIVER_TYPE_UNKNOWN, flags);
        let (graphics, context) =
            create(usual | D3D11_CREATE_DEVICE_VIDEO_SUPPORT).or_else(|_| create(usual))?;
        let protection: ID3D11Multithread = context.cast()?;
        let _ = unsafe { protection.SetMultithreadProtected(true) };
        Ok(Self {
            adapter: adapter.clone(),
            graphics,
            context,
        })
    }

    pub fn create_picture(&self, width: u32, height: u32) -> Result<ID3D11Texture2D> {
        let uses = D3D11_BIND_FLAG(D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0);
        self.create_texture(
            (width, height),
            D3D11_USAGE_DEFAULT,
            uses,
            D3D11_CPU_ACCESS_FLAG::default(),
        )
    }

    pub fn create_readable_picture(&self, width: u32, height: u32) -> Result<ID3D11Texture2D> {
        self.create_texture(
            (width, height),
            D3D11_USAGE_STAGING,
            D3D11_BIND_FLAG::default(),
            D3D11_CPU_ACCESS_READ,
        )
    }

    fn create_texture(
        &self,
        (width, height): (u32, u32),
        usage: D3D11_USAGE,
        uses: D3D11_BIND_FLAG,
        access: D3D11_CPU_ACCESS_FLAG,
    ) -> Result<ID3D11Texture2D> {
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
            Usage: usage,
            BindFlags: uses.0 as u32,
            CPUAccessFlags: access.0 as u32,
            MiscFlags: 0,
        };
        let mut texture = None;
        unsafe {
            self.graphics
                .CreateTexture2D(&raw const details, None, Some(&raw mut texture))
        }?;
        texture.ok_or_else(Error::empty)
    }
}

pub fn create_device(
    adapter: Option<&IDXGIAdapter>,
    kind: D3D_DRIVER_TYPE,
    flags: D3D11_CREATE_DEVICE_FLAG,
) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(
            adapter,
            kind,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&raw mut device),
            None,
            Some(&raw mut context),
        )
    }?;
    device.zip(context).ok_or_else(Error::empty)
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};

    use super::*;

    #[test]
    fn driver_version_is_read_like_windows_shows_it() {
        let version = (32 << 48) | (15 << 16) | 6_247;
        assert_eq!(version_text(version), "32.0.15.6247");
    }

    #[test]
    fn only_known_makers_are_named() {
        assert_eq!(maker_of(0x1002), Some(Maker::Amd));
        assert_eq!(maker_of(0x1414), None);
    }

    #[test]
    fn main_monitor_belongs_to_one_adapter_and_an_unknown_one_to_the_first() {
        let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        let known = adapters().unwrap();
        let owners: Vec<&Adapter> = known
            .iter()
            .filter(|adapter| adapter.has_monitor(monitor))
            .collect();
        assert_eq!(owners.len(), 1);
        assert_eq!(adapter_of(monitor.0 as isize).unwrap().luid, owners[0].luid);
        let unknown = adapter_of(0).unwrap();
        assert_eq!(unknown.luid, known[0].luid);
    }

    #[test]
    fn every_adapter_gives_a_protected_device_with_video_pictures() {
        for adapter in adapters().unwrap() {
            let device = Device::new(&adapter).unwrap();
            let protection: ID3D11Multithread = device.context.cast().unwrap();
            assert!(unsafe { protection.GetMultithreadProtected() }.as_bool());
            device.create_picture(1_918, 1_078).unwrap();
            device.create_readable_picture(202, 162).unwrap();
            assert!(device.create_picture(201, 161).is_err());
        }
    }
}

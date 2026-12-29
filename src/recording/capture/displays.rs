use std::ptr::null_mut;

use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_TYPE,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput, IDXGIOutput6,
};
use windows::Win32::Graphics::Gdi::HMONITOR as GraphicsMonitor;
use windows_core::{Interface, Result};
use windows_sys::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW,
    MonitorFromWindow,
};

use super::{Loss, Outcome, SCREEN_LIGHT_NITS, Target};
use crate::capture::monitors;
use crate::geometry::Bounds;
use crate::picture::Picture;
use crate::recording::gpu::output_of;
use crate::win::{bounds_of, from_wide};

const WHITE_LEVEL_UNIT: f32 = SCREEN_LIGHT_NITS / 1000.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    pub name: String,
    pub bounds: Bounds,
    pub monitor: isize,
}

pub fn displays() -> Vec<Display> {
    monitors().into_iter().filter_map(display).collect()
}

pub fn display_of(target: &Target) -> Option<Display> {
    match target {
        Target::Window(window) => display_under(*window),
        _ => most_covered(target, displays()),
    }
}

fn most_covered(target: &Target, displays: Vec<Display>) -> Option<Display> {
    let covered = |display: &Display| {
        let common = match target {
            Target::Region(area) => display.bounds.common_with(area),
            Target::Screen(name) if display.name == *name => display.bounds,
            _ => Bounds::default(),
        };
        i64::from(common.width.max(0)) * i64::from(common.height.max(0))
    };
    displays
        .into_iter()
        .filter(|display| covered(display) > 0)
        .max_by_key(covered)
}

pub fn display_under(window: isize) -> Option<Display> {
    display(unsafe { MonitorFromWindow(window as HWND, MONITOR_DEFAULTTONEAREST) })
}

fn display(monitor: HMONITOR) -> Option<Display> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let details = (&raw mut info).cast::<MONITORINFO>();
    let is_known = unsafe { GetMonitorInfoW(monitor, details) } != 0;
    is_known.then(|| Display {
        name: from_wide(&info.szDevice),
        bounds: bounds_of(&info.monitorInfo.rcMonitor),
        monitor: monitor as isize,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub name: String,
    pub monitor: isize,
    pub cut: Bounds,
    pub place: Bounds,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub size: (u32, u32),
    pub tiles: Vec<Tile>,
}

impl Layout {
    pub fn now(target: &Target) -> Outcome<Self> {
        Self::new(target, &displays())
    }

    fn new(target: &Target, displays: &[Display]) -> Outcome<Self> {
        let area = match target {
            Target::Screen(name) => {
                displays
                    .iter()
                    .find(|display| display.name == *name)
                    .ok_or(Loss::Gone)?
                    .bounds
            }
            Target::Region(area) => *area,
            Target::Window(_) => return Err(Loss::Broken(E_INVALIDARG.0)),
        };
        if area.is_empty() || area.width.max(area.height) > Picture::MAX_SIDE as i32 {
            return Err(Loss::Broken(E_INVALIDARG.0));
        }
        let is_wanted = |display: &&Display| match target {
            Target::Screen(name) => display.name == *name,
            _ => true,
        };
        let tiles: Vec<Tile> = displays
            .iter()
            .filter(is_wanted)
            .filter_map(|display| Tile::new(display, &area))
            .collect();
        if tiles.is_empty() {
            return Err(Loss::Gone);
        }
        Ok(Self {
            size: (area.width as u32, area.height as u32),
            tiles,
        })
    }
}

impl Tile {
    fn new(display: &Display, area: &Bounds) -> Option<Self> {
        let common = display.bounds.common_with(area);
        let seen_from = |origin: &Bounds| Bounds {
            x: common.x - origin.x,
            y: common.y - origin.y,
            ..common
        };
        (!common.is_empty()).then(|| Self {
            name: display.name.clone(),
            monitor: display.monitor,
            cut: seen_from(&display.bounds),
            place: seen_from(area),
        })
    }
}

pub struct Outputs(IDXGIFactory1);

impl Outputs {
    pub fn new() -> Result<Self> {
        Ok(Self(unsafe { CreateDXGIFactory1() }?))
    }

    pub fn refresh(&mut self) {
        if unsafe { self.0.IsCurrent() }.as_bool() {
            return;
        }
        if let Ok(outputs) = Self::new() {
            *self = outputs;
        }
    }

    pub fn find(&self, monitor: isize) -> Option<IDXGIOutput> {
        let monitor = GraphicsMonitor(monitor as *mut _);
        (0..)
            .map_while(|index| unsafe { self.0.EnumAdapters1(index) }.ok())
            .find_map(|adapter| output_of(&adapter, monitor))
    }

    pub fn white(&self, monitor: isize, name: &str, known: Option<f32>) -> Option<f32> {
        white_in(self.color_space(monitor), || white_level(name), known)
    }

    fn color_space(&self, monitor: isize) -> Option<DXGI_COLOR_SPACE_TYPE> {
        let output: IDXGIOutput6 = self.find(monitor)?.cast().ok()?;
        Some(unsafe { output.GetDesc1() }.ok()?.ColorSpace)
    }
}

fn white_in(
    space: Option<DXGI_COLOR_SPACE_TYPE>,
    level: impl FnOnce() -> Option<f32>,
    known: Option<f32>,
) -> Option<f32> {
    match space {
        None => known,
        Some(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) => {
            Some(level().or(known).unwrap_or(SCREEN_LIGHT_NITS))
        }
        Some(_) => None,
    }
}

fn white_level(name: &str) -> Option<f32> {
    let (mut path_count, mut mode_count) = (0, 0);
    unsafe {
        GetDisplayConfigBufferSizes(
            QDC_ONLY_ACTIVE_PATHS,
            &raw mut path_count,
            &raw mut mode_count,
        )
    };
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
    let status = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &raw mut path_count,
            paths.as_mut_ptr(),
            &raw mut mode_count,
            modes.as_mut_ptr(),
            null_mut(),
        )
    };
    if status != 0 {
        return None;
    }
    let path = paths.iter().take(path_count as usize).find(|path| {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        source.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: size_of_val(&source) as u32,
            adapterId: path.sourceInfo.adapterId,
            id: path.sourceInfo.id,
        };
        let status = unsafe { DisplayConfigGetDeviceInfo((&raw mut source).cast()) };
        status == 0 && from_wide(&source.viewGdiDeviceName) == name
    })?;
    let mut level = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
    level.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
        size: size_of_val(&level) as u32,
        adapterId: path.targetInfo.adapterId,
        id: path.targetInfo.id,
    };
    let status = unsafe { DisplayConfigGetDeviceInfo((&raw mut level).cast()) };
    let nits = level.SDRWhiteLevel as f32 * WHITE_LEVEL_UNIT;
    (status == 0 && nits > 0.0).then_some(nits)
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;

    use super::*;

    fn two_displays() -> Vec<Display> {
        [
            ("first", Bounds::sized(0, 0, 2560, 1440), 1),
            ("second", Bounds::sized(-1920, 200, 1920, 1080), 2),
        ]
        .map(|(name, bounds, monitor)| Display {
            name: name.to_owned(),
            bounds,
            monitor,
        })
        .to_vec()
    }

    #[test]
    fn region_over_two_screens_is_joined_from_two_cuts() {
        let region = Target::Region(Bounds::sized(-100, 100, 300, 400));
        let layout = Layout::new(&region, &two_displays()).unwrap();
        assert_eq!(layout.size, (300, 400));
        let parts: Vec<_> = layout
            .tiles
            .iter()
            .map(|tile| (tile.monitor, tile.cut, tile.place))
            .collect();
        let expected = [
            (
                1,
                Bounds::sized(0, 100, 200, 400),
                Bounds::sized(100, 0, 200, 400),
            ),
            (
                2,
                Bounds::sized(1820, 0, 100, 300),
                Bounds::sized(0, 100, 100, 300),
            ),
        ];
        assert_eq!(parts, expected);
    }

    #[test]
    fn screen_is_taken_whole_wherever_it_lies() {
        let layout = Layout::new(&Target::Screen("second".into()), &two_displays()).unwrap();
        assert_eq!(layout.size, (1920, 1080));
        assert_eq!(layout.tiles.len(), 1);
        assert_eq!(layout.tiles[0].cut, Bounds::sized(0, 0, 1920, 1080));
        assert_eq!(layout.tiles[0].place, Bounds::sized(0, 0, 1920, 1080));
    }

    #[test]
    fn region_belongs_to_the_screen_that_holds_most_of_it() {
        for (target, monitor) in [
            (Target::Region(Bounds::sized(-100, 300, 300, 400)), 1),
            (Target::Region(Bounds::sized(-200, 300, 300, 400)), 2),
            (Target::Screen("second".into()), 2),
        ] {
            let display = most_covered(&target, two_displays()).unwrap();
            assert_eq!(display.monitor, monitor);
        }
    }

    #[test]
    fn target_outside_every_screen_belongs_to_none() {
        for target in [
            Target::Region(Bounds::sized(5_000, 5_000, 100, 100)),
            Target::Region(Bounds::default()),
            Target::Screen("third".into()),
        ] {
            assert_eq!(most_covered(&target, two_displays()), None);
        }
    }

    #[test]
    fn missing_screen_is_gone_and_empty_region_is_refused() {
        let find = |target: Target| Layout::new(&target, &two_displays()).map(|_| ());
        assert_eq!(find(Target::Screen("third".into())), Err(Loss::Gone));
        assert_eq!(
            find(Target::Region(Bounds::sized(5_000, 0, 100, 100))),
            Err(Loss::Gone)
        );
        let refused = Err(Loss::Broken(E_INVALIDARG.0));
        assert_eq!(find(Target::Region(Bounds::sized(0, 0, 0, 100))), refused);
        assert_eq!(
            find(Target::Region(Bounds::sized(0, 0, 20_000, 100))),
            refused
        );
    }

    #[test]
    fn unread_white_level_stays_the_known_one() {
        let bright = Some(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
        let usual = Some(DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
        for (space, level, known, expected) in [
            (bright, Some(240.0), Some(200.0), Some(240.0)),
            (bright, None, Some(200.0), Some(200.0)),
            (bright, None, None, Some(SCREEN_LIGHT_NITS)),
            (None, Some(240.0), Some(200.0), Some(200.0)),
            (usual, Some(240.0), Some(200.0), None),
        ] {
            assert_eq!(white_in(space, || level, known), expected);
        }
    }

    #[test]
    fn known_displays_have_a_name_and_a_place() {
        let displays = displays();
        assert!(!displays.is_empty());
        for display in displays {
            assert!(!display.name.is_empty());
            assert!(!display.bounds.is_empty());
            let layout = Layout::now(&Target::Screen(display.name)).unwrap();
            assert_eq!(layout.tiles[0].monitor, display.monitor);
        }
    }
}

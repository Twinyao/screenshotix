use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_ACCESSDENIED, POINT};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11PixelShader, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION,
    DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_INVALID_CALL, DXGI_ERROR_SESSION_DISCONNECTED,
    DXGI_ERROR_UNSUPPORTED, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    DXGI_OUTDUPL_POINTER_SHAPE_INFO, IDXGIOutput1, IDXGIOutput5, IDXGIOutputDuplication,
    IDXGIResource,
};
use windows_core::{Error, HRESULT, Interface, Result};

use super::displays::{Layout, Outputs, Tile};
use super::pointer::{Pointer, Shape};
use super::watch::Watch;
use super::{Ending, Entry, Job, Outcome, SCREEN_LIGHT_NITS, Source, box_of};
use crate::geometry::Bounds;
use crate::recording::compose::shaders;
use crate::recording::compose::stage::{Stage, Surface, pixel_shader};
use crate::recording::signal::{Alarm, Wake};
use crate::recording::timeline::{MILLISECOND, Moment};

const LONGEST_REFUSAL: Duration = Duration::from_secs(3);
const LOOKS_PER_FRAME: i64 = 4;
const SHORTEST_PERIOD: i64 = MILLISECOND;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Constants {
    turn: Turn,
    pointer_place: [i32; 2],
    pointer_size: [i32; 2],
    is_pointer_inverting: i32,
    white: f32,
    unused: [i32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Turn {
    start: [i32; 2],
    right: [i32; 2],
    down: [i32; 2],
}

impl Turn {
    fn new(rotation: DXGI_MODE_ROTATION, cut: &Bounds) -> Self {
        let (last_x, last_y) = (cut.width - 1, cut.height - 1);
        let (start, right, down) = match rotation {
            DXGI_MODE_ROTATION_ROTATE90 => ([0, last_x], [0, -1], [1, 0]),
            DXGI_MODE_ROTATION_ROTATE180 => ([last_x, last_y], [-1, 0], [0, -1]),
            DXGI_MODE_ROTATION_ROTATE270 => ([last_y, 0], [0, 1], [-1, 0]),
            _ => ([0, 0], [1, 0], [0, 1]),
        };
        Self { start, right, down }
    }
}

const fn is_sideways(rotation: DXGI_MODE_ROTATION) -> bool {
    matches!(
        rotation,
        DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270
    )
}

fn turned_cut(rotation: DXGI_MODE_ROTATION, cut: &Bounds, screen: (i32, i32)) -> Bounds {
    let right = screen.0 - cut.x - cut.width;
    let below = screen.1 - cut.y - cut.height;
    let (x, y) = match rotation {
        DXGI_MODE_ROTATION_ROTATE90 => (cut.y, right),
        DXGI_MODE_ROTATION_ROTATE180 => (right, below),
        DXGI_MODE_ROTATION_ROTATE270 => (below, cut.x),
        _ => return *cut,
    };
    let (width, height) = if is_sideways(rotation) {
        (cut.height, cut.width)
    } else {
        (cut.width, cut.height)
    };
    Bounds::sized(x, y, width, height)
}

pub struct Duplication {
    watch: Watch,
    painter: Painter,
    alarm: Alarm,
    screens: Vec<Screen>,
}

impl Source for Duplication {
    fn open(job: &Job) -> Outcome<Self> {
        let layout = Layout::now(&job.request.target)?;
        job.prepare(layout.tiles.len(), Some(layout.size));
        let tiles = layout.tiles.clone();
        let watch = Watch::new(Some(layout))?;
        let screens = tiles
            .into_iter()
            .map(|tile| Screen::open(tile, &job.device, &watch.outputs))
            .collect::<Result<_>>()?;
        Ok(Self {
            watch,
            painter: Painter::new(&job.device)?,
            alarm: Alarm::new()?,
            screens,
        })
    }

    fn run(&mut self, job: &Job) -> Ending {
        let period = || (job.frame() / LOOKS_PER_FRAME).max(SHORTEST_PERIOD);
        while self.alarm.wait(period(), &job.stop) == Wake::InTime {
            if let Err(loss) = self.advance(job) {
                return Ending::Lost(loss);
            }
        }
        Ending::Stopped
    }
}

impl Duplication {
    fn advance(&mut self, job: &Job) -> Outcome<()> {
        for (index, screen) in self.screens.iter_mut().enumerate() {
            let is_shown = job.request.is_cursor_shown;
            let Some(time) = screen.update(&self.painter.stage, is_shown)? else {
                continue;
            };
            let Some(desk) = &screen.desk else {
                continue;
            };
            let entry = Entry {
                time,
                place: screen.tile.place,
                white: desk.white,
            };
            job.write(index, entry, desk.format, |surface| {
                self.painter
                    .paint(desk, &screen.tile.cut, screen.pointer.as_ref(), surface);
            })?;
        }
        if self.watch.check(job)? {
            for screen in &mut self.screens {
                screen.adapt(&self.watch.outputs)?;
            }
        }
        Ok(())
    }
}

struct Desk {
    surface: Surface,
    format: DXGI_FORMAT,
    turn: Turn,
    white: Option<f32>,
}

struct Placed {
    pointer: Pointer,
    at: POINT,
    is_visible: bool,
}

impl Placed {
    fn is_seen_in(&self, cut: &Bounds) -> bool {
        let (width, height) = self.pointer.size;
        let area = Bounds::sized(self.at.x, self.at.y, width as i32, height as i32);
        self.is_visible && !area.common_with(cut).is_empty()
    }
}

struct Screen {
    tile: Tile,
    device: ID3D11Device,
    link: Option<IDXGIOutputDuplication>,
    lost: Instant,
    white: Option<f32>,
    desk: Option<Desk>,
    pointer: Option<Placed>,
    shape: Vec<u8>,
}

impl Screen {
    fn open(tile: Tile, device: &ID3D11Device, outputs: &Outputs) -> Result<Self> {
        let white = outputs.white(tile.monitor, &tile.name, None);
        let link = duplicate(device, outputs, tile.monitor, white)?;
        Ok(Self {
            tile,
            device: device.clone(),
            link: Some(link),
            lost: Instant::now(),
            white,
            desk: None,
            pointer: None,
            shape: Vec::new(),
        })
    }

    fn adapt(&mut self, outputs: &Outputs) -> Result<()> {
        self.white = outputs.white(self.tile.monitor, &self.tile.name, self.white);
        if self.link.is_some() {
            return Ok(());
        }
        self.reconnect(duplicate(
            &self.device,
            outputs,
            self.tile.monitor,
            self.white,
        ))
    }

    fn reconnect(&mut self, link: Result<IDXGIOutputDuplication>) -> Result<()> {
        match link {
            Ok(link) => self.link = Some(link),
            Err(error) if is_shut_out(error.code()) => self.lost = Instant::now(),
            Err(_) if self.lost.elapsed() < LONGEST_REFUSAL => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    fn update(&mut self, stage: &Stage, is_pointer_shown: bool) -> Result<Option<Moment>> {
        let Some(link) = self.link.clone() else {
            return Ok(None);
        };
        let result = self.take(&link, stage, is_pointer_shown);
        if let Err(error) = &result
            && is_link_lost(error.code())
        {
            self.link = None;
            self.lost = Instant::now();
            return Ok(None);
        }
        result
    }

    fn take(
        &mut self,
        link: &IDXGIOutputDuplication,
        stage: &Stage,
        is_pointer_shown: bool,
    ) -> Result<Option<Moment>> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        let result = unsafe { link.AcquireNextFrame(0, &raw mut info, &raw mut resource) };
        if let Err(error) = result {
            let is_quiet = error.code() == DXGI_ERROR_WAIT_TIMEOUT;
            return if is_quiet { Ok(None) } else { Err(error) };
        }
        let _taken = Taken(link);
        let is_new = info.LastPresentTime != 0;
        if let Some(resource) = resource.filter(|_| is_new) {
            self.keep(link, &resource, stage)?;
        }
        let is_moved =
            is_pointer_shown && info.LastMouseUpdateTime != 0 && self.follow(link, &info)?;
        let moved = if is_moved {
            info.LastMouseUpdateTime
        } else {
            0
        };
        Ok((is_new || is_moved).then(|| Moment::of_counter(info.LastPresentTime.max(moved))))
    }

    fn keep(
        &mut self,
        link: &IDXGIOutputDuplication,
        resource: &IDXGIResource,
        stage: &Stage,
    ) -> Result<()> {
        let texture: ID3D11Texture2D = resource.cast()?;
        let mut details = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&raw mut details) };
        let rotation = unsafe { link.GetDesc() }.Rotation;
        let native = (details.Width as i32, details.Height as i32);
        let screen = if is_sideways(rotation) {
            (native.1, native.0)
        } else {
            native
        };
        let cut = turned_cut(rotation, &self.tile.cut, screen);
        if cut.common_with(&Bounds::sized(0, 0, native.0, native.1)) != cut {
            return Ok(());
        }
        let (format, size) = (details.Format, (cut.width as u32, cut.height as u32));
        let surface = match self.desk.take().map(|desk| desk.surface) {
            Some(surface) if surface.has_room(format, size) => surface,
            _ => Surface::new(&self.device, format, size)?,
        };
        let area = box_of(&cut);
        unsafe {
            stage.context.CopySubresourceRegion(
                &surface.texture,
                0,
                0,
                0,
                0,
                &texture,
                0,
                Some(&raw const area),
            );
        }
        self.desk = Some(Desk {
            surface,
            format,
            turn: Turn::new(rotation, &self.tile.cut),
            white: (format == DXGI_FORMAT_R16G16B16A16_FLOAT)
                .then(|| self.white.unwrap_or(SCREEN_LIGHT_NITS)),
        });
        Ok(())
    }

    fn follow(
        &mut self,
        link: &IDXGIOutputDuplication,
        info: &DXGI_OUTDUPL_FRAME_INFO,
    ) -> Result<bool> {
        let was_seen = self.is_pointer_seen();
        if info.PointerShapeBufferSize > 0 {
            self.shape.resize(info.PointerShapeBufferSize as usize, 0);
            let mut length = info.PointerShapeBufferSize;
            let mut details = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
            unsafe {
                link.GetFramePointerShape(
                    length,
                    self.shape.as_mut_ptr().cast(),
                    &raw mut length,
                    &raw mut details,
                )
            }?;
            self.pointer = match Shape::new(&details, &self.shape) {
                Some(shape) => Some(Placed {
                    pointer: shape.upload(&self.device)?,
                    at: POINT::default(),
                    is_visible: false,
                }),
                None => None,
            };
        }
        if let Some(placed) = &mut self.pointer {
            placed.at = info.PointerPosition.Position;
            placed.is_visible = info.PointerPosition.Visible.as_bool();
        }
        Ok(was_seen || self.is_pointer_seen())
    }

    fn is_pointer_seen(&self) -> bool {
        let cut = &self.tile.cut;
        self.pointer
            .as_ref()
            .is_some_and(|pointer| pointer.is_seen_in(cut))
    }
}

const fn is_shut_out(code: HRESULT) -> bool {
    matches!(
        code,
        DXGI_ERROR_ACCESS_LOST | DXGI_ERROR_SESSION_DISCONNECTED | E_ACCESSDENIED
    )
}

const fn is_link_lost(code: HRESULT) -> bool {
    is_shut_out(code) || matches!(code, DXGI_ERROR_INVALID_CALL)
}

struct Taken<'a>(&'a IDXGIOutputDuplication);

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        let _ = unsafe { self.0.ReleaseFrame() };
    }
}

fn duplicate(
    device: &ID3D11Device,
    outputs: &Outputs,
    monitor: isize,
    white: Option<f32>,
) -> Result<IDXGIOutputDuplication> {
    let output = outputs
        .find(monitor)
        .ok_or_else(|| Error::from(DXGI_ERROR_UNSUPPORTED))?;
    let formats = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM];
    let formats = &formats[usize::from(white.is_none())..];
    match output.cast::<IDXGIOutput5>() {
        Ok(output) => unsafe { output.DuplicateOutput1(device, 0, formats) },
        Err(_) => unsafe { output.cast::<IDXGIOutput1>()?.DuplicateOutput(device) },
    }
}

struct Painter {
    stage: Stage,
    shader: ID3D11PixelShader,
}

impl Painter {
    fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            stage: Stage::new(device)?,
            shader: pixel_shader(device, shaders::DESK)?,
        })
    }

    fn paint(&self, desk: &Desk, cut: &Bounds, pointer: Option<&Placed>, surface: &Surface) {
        let mut constants = Constants {
            turn: desk.turn,
            white: desk.white.map_or(0.0, |white| white / SCREEN_LIGHT_NITS),
            ..Default::default()
        };
        let pointer = pointer.filter(|placed| placed.is_seen_in(cut));
        if let Some(Placed { pointer, at, .. }) = pointer {
            constants.pointer_place = [at.x - cut.x, at.y - cut.y];
            constants.pointer_size = [pointer.size.0 as i32, pointer.size.1 as i32];
            constants.is_pointer_inverting = pointer.is_inverting.into();
        }
        let sources = [
            Some(&desk.surface.view),
            pointer.map(|placed| &placed.pointer.view),
        ];
        let area = Bounds::sized(0, 0, cut.width, cut.height);
        self.stage
            .draw(&self.shader, &constants, sources, &surface.target, &area);
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_MODE_ROTATION_IDENTITY;
    use windows::Win32::Graphics::Dxgi::{
        DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_NOT_CURRENTLY_AVAILABLE,
        DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR,
    };

    use super::*;
    use crate::recording::compose::testing::{pixels_of, surface_with, warp_device};

    const CUT: Bounds = Bounds::sized(3, 1, 4, 2);
    const SCREEN: (i32, i32) = (10, 6);
    const ROTATIONS: [DXGI_MODE_ROTATION; 4] = [
        DXGI_MODE_ROTATION_IDENTITY,
        DXGI_MODE_ROTATION_ROTATE90,
        DXGI_MODE_ROTATION_ROTATE180,
        DXGI_MODE_ROTATION_ROTATE270,
    ];

    fn upright_place(rotation: DXGI_MODE_ROTATION, (x, y): (i32, i32)) -> (i32, i32) {
        match rotation {
            DXGI_MODE_ROTATION_ROTATE90 => (SCREEN.0 - 1 - y, x),
            DXGI_MODE_ROTATION_ROTATE180 => (SCREEN.0 - 1 - x, SCREEN.1 - 1 - y),
            DXGI_MODE_ROTATION_ROTATE270 => (y, SCREEN.1 - 1 - x),
            _ => (x, y),
        }
    }

    fn painted(desk: &Desk, pointer: Option<&Placed>) -> Vec<[f32; 4]> {
        let device = warp_device();
        let painter = Painter::new(&device).unwrap();
        let size = (CUT.width as u32, CUT.height as u32);
        let surface = Surface::new(&device, desk.format, size).unwrap();
        painter.paint(desk, &CUT, pointer, &surface);
        pixels_of(&device, &surface.texture, desk.format, size)
    }

    fn even_desk(format: DXGI_FORMAT, light: f32, white: Option<f32>) -> Desk {
        let pixels = vec![[light, light, light, 1.0]; 8];
        Desk {
            surface: surface_with(&warp_device(), format, (4, 2), &pixels),
            format,
            turn: Turn::new(DXGI_MODE_ROTATION_IDENTITY, &CUT),
            white,
        }
    }

    fn placed(is_inverting: bool, pixels: [[u8; 4]; 2]) -> Placed {
        let kind = if is_inverting {
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR
        } else {
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR
        };
        let info = DXGI_OUTDUPL_POINTER_SHAPE_INFO {
            Type: kind.0 as u32,
            Width: 2,
            Height: 1,
            Pitch: 8,
            ..Default::default()
        };
        let shape = Shape::new(&info, &pixels.concat()).unwrap();
        Placed {
            pointer: shape.upload(&warp_device()).unwrap(),
            at: POINT { x: 4, y: 2 },
            is_visible: true,
        }
    }

    fn close(found: [f32; 4], expected: f32) -> bool {
        found[..3]
            .iter()
            .all(|value| (value - expected).abs() < 0.003)
    }

    #[test]
    fn secure_desktop_is_waited_out_and_a_lasting_refusal_is_told() {
        let mut screen = Screen {
            tile: Tile {
                name: "first".to_owned(),
                monitor: 0,
                cut: CUT,
                place: CUT,
            },
            device: warp_device(),
            link: None,
            lost: Instant::now(),
            white: None,
            desk: None,
            pointer: None,
            shape: Vec::new(),
        };
        let refusals = [DXGI_ERROR_UNSUPPORTED, DXGI_ERROR_NOT_CURRENTLY_AVAILABLE];
        for code in refusals {
            assert!(screen.reconnect(Err(code.into())).is_ok());
        }
        for code in refusals {
            screen.lost = Instant::now().checked_sub(LONGEST_REFUSAL).unwrap();
            let told = screen.reconnect(Err(code.into())).unwrap_err();
            assert_eq!(told.code(), code);
            assert!(screen.reconnect(Err(E_ACCESSDENIED.into())).is_ok());
            assert!(screen.reconnect(Err(code.into())).is_ok());
        }
    }

    #[test]
    fn only_a_lost_link_is_opened_again() {
        for code in [
            DXGI_ERROR_ACCESS_LOST,
            DXGI_ERROR_SESSION_DISCONNECTED,
            DXGI_ERROR_INVALID_CALL,
            E_ACCESSDENIED,
        ] {
            assert!(is_link_lost(code));
        }
        assert!(!is_link_lost(DXGI_ERROR_DEVICE_REMOVED));
    }

    #[test]
    fn cut_of_a_turned_screen_is_upright_again() {
        for rotation in ROTATIONS {
            let cut = turned_cut(rotation, &CUT, SCREEN);
            let size = (cut.width as u32, cut.height as u32);
            let format = DXGI_FORMAT_R16G16B16A16_FLOAT;
            let pixels: Vec<[f32; 4]> = (0..cut.width * cut.height)
                .map(|index| (cut.x + index % cut.width, cut.y + index / cut.width))
                .map(|place| upright_place(rotation, place))
                .map(|(x, y)| [x as f32, y as f32, 0.0, 1.0])
                .collect();
            let desk = Desk {
                surface: surface_with(&warp_device(), format, size, &pixels),
                format,
                turn: Turn::new(rotation, &CUT),
                white: None,
            };
            let expected: Vec<[f32; 4]> = (0..CUT.width * CUT.height)
                .map(|index| (CUT.x + index % CUT.width, CUT.y + index / CUT.width))
                .map(|(x, y)| [x as f32, y as f32, 0.0, 1.0])
                .collect();
            assert_eq!(painted(&desk, None), expected, "{rotation:?}");
        }
    }

    #[test]
    fn color_pointer_is_mixed_and_inverting_one_turns_the_picture_over() {
        let desk = even_desk(DXGI_FORMAT_B8G8R8A8_UNORM, 200.0 / 255.0, None);
        let half = painted(&desk, Some(&placed(false, [[0, 0, 0, 128], [255; 4]])));
        assert!(close(half[4], 200.0 / 255.0));
        assert!(close(half[5], 200.0 / 255.0 * 127.0 / 255.0));
        assert!(close(half[6], 1.0));
        assert!(close(half[1], 200.0 / 255.0));
        let turned = painted(&desk, Some(&placed(true, [[255; 4], [9, 9, 9, 0]])));
        assert!(close(turned[5], 55.0 / 255.0));
        assert!(close(turned[6], 9.0 / 255.0));
    }

    #[test]
    fn pointer_on_a_bright_screen_is_as_white_as_its_windows() {
        let desk = even_desk(DXGI_FORMAT_R16G16B16A16_FLOAT, 6.0, Some(240.0));
        let shown = painted(&desk, Some(&placed(false, [[255; 4], [0, 0, 0, 0]])));
        assert!(close(shown[5], 3.0));
        assert!(close(shown[6], 6.0));
        let kept = painted(
            &desk,
            Some(&placed(true, [[0, 0, 0, 255], [255, 255, 255, 0]])),
        );
        assert!(close(kept[5], 6.0));
        assert!(close(kept[6], 3.0));
    }

    #[test]
    fn only_a_visible_pointer_over_the_cut_is_seen() {
        let mut pointer = placed(false, [[255; 4]; 2]);
        for (x, y, is_seen) in [
            (4, 2, true),
            (2, 1, true),
            (1, 1, false),
            (6, 2, true),
            (7, 2, false),
            (4, 0, false),
            (4, 3, false),
        ] {
            pointer.at = POINT { x, y };
            assert_eq!(pointer.is_seen_in(&CUT), is_seen, "{x} {y}");
        }
        pointer.at = POINT { x: 4, y: 2 };
        pointer.is_visible = false;
        assert!(!pointer.is_seen_in(&CUT));
    }

    #[test]
    fn hidden_pointer_is_not_painted() {
        let desk = even_desk(DXGI_FORMAT_B8G8R8A8_UNORM, 0.0, None);
        let mut pointer = placed(false, [[255; 4]; 2]);
        pointer.is_visible = false;
        let pixels = painted(&desk, Some(&pointer));
        assert!(pixels.iter().all(|pixel| close(*pixel, 0.0)));
    }
}

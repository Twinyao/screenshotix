use std::path::PathBuf;

use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::NAME;
use crate::geometry::Bounds;

const FARTHEST: u32 = 65_535;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Codec {
    #[default]
    H264,
    H265,
    Av1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Maker {
    Nvidia,
    Amd,
    Intel,
    Processor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Compression {
    pub codec: Codec,
    pub maker: Maker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    Original = 0,
    Lines2160 = 2160,
    Lines1440 = 1440,
    Lines1080 = 1080,
    Lines900 = 900,
    Lines720 = 720,
    Lines540 = 540,
    Lines480 = 480,
    Lines360 = 360,
}

impl Size {
    pub const ALL: [Self; 9] = [
        Self::Original,
        Self::Lines2160,
        Self::Lines1440,
        Self::Lines1080,
        Self::Lines900,
        Self::Lines720,
        Self::Lines540,
        Self::Lines480,
        Self::Lines360,
    ];

    pub const fn lines(self) -> Option<u32> {
        match self {
            Self::Original => None,
            limited => Some(limited as u32),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rate {
    Fps10 = 10,
    Fps15 = 15,
    Fps20 = 20,
    Fps30 = 30,
    Fps60 = 60,
    Fps120 = 120,
    Fps144 = 144,
    Fps240 = 240,
}

impl Rate {
    pub const ALL: [Self; 8] = [
        Self::Fps10,
        Self::Fps15,
        Self::Fps20,
        Self::Fps30,
        Self::Fps60,
        Self::Fps120,
        Self::Fps144,
        Self::Fps240,
    ];

    pub const fn frames(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    Low,
    Medium,
    High,
    VeryHigh,
    Highest,
    Own,
}

impl Quality {
    pub const ALL: [Self; 6] = [
        Self::Low,
        Self::Medium,
        Self::High,
        Self::VeryHigh,
        Self::Highest,
        Self::Own,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SoundBitrate {
    Kbit96 = 96,
    Kbit128 = 128,
    Kbit160 = 160,
    Kbit192 = 192,
}

impl SoundBitrate {
    pub const ALL: [Self; 4] = [Self::Kbit96, Self::Kbit128, Self::Kbit160, Self::Kbit192];

    pub const fn kilobits(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub identity: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    Usual,
    Device(Device),
    Program { file: PathBuf, name: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sound {
    pub is_on: bool,
    #[serde(deserialize_with = "nearest_number")]
    pub volume: u32,
    pub origin: Origin,
}

impl Sound {
    pub const USUAL_VOLUME: u32 = 100;
    pub const LOUDEST: u32 = 200;

    const fn usual(is_on: bool) -> Self {
        Self {
            is_on,
            volume: Self::USUAL_VOLUME,
            origin: Origin::Usual,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    Circle,
    Square,
    Wide,
}

impl Shape {
    pub const ALL: [Self; 3] = [Self::Circle, Self::Square, Self::Wide];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraSize {
    Small,
    Medium,
    Large,
}

impl CameraSize {
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub is_on: bool,
    pub device: Option<Device>,
    pub shape: Shape,
    pub size: CameraSize,
    pub is_mirrored: bool,
    pub place: Option<Place>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Countdown {
    None = 0,
    Seconds3 = 3,
    Seconds5 = 5,
    Seconds10 = 10,
}

impl Countdown {
    pub const ALL: [Self; 4] = [Self::None, Self::Seconds3, Self::Seconds5, Self::Seconds10];

    pub const fn seconds(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutomaticStop {
    Never = 0,
    Minutes15 = 15,
    Minutes30 = 30,
    Minutes60 = 60,
}

impl AutomaticStop {
    pub const ALL: [Self; 4] = [
        Self::Never,
        Self::Minutes15,
        Self::Minutes30,
        Self::Minutes60,
    ];

    pub const fn minutes(self) -> Option<u32> {
        match self {
            Self::Never => None,
            limited => Some(limited as u32),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AfterRecording {
    View,
    Copy,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Bounds")]
struct StoredBounds {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region(#[serde(with = "StoredBounds")] pub Bounds);

impl Region {
    pub const SMALLEST_SIDE: u32 = 160;

    fn is_possible(&self) -> bool {
        let Bounds {
            x,
            y,
            width,
            height,
        } = self.0;
        let is_near = |place: i32| place.unsigned_abs() <= FARTHEST;
        let is_usable = |length: i32| {
            u32::try_from(length)
                .is_ok_and(|length| (Self::SMALLEST_SIDE..=FARTHEST).contains(&length))
        };
        is_near(x) && is_near(y) && is_usable(width) && is_usable(height)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Video {
    pub size: Size,
    pub rate: Rate,
    pub quality: Quality,
    #[serde(deserialize_with = "nearest_number")]
    pub bitrate: u32,
    pub compression: Option<Compression>,
    pub sound_bitrate: SoundBitrate,
    pub computer: Sound,
    pub microphone: Sound,
    pub camera: Camera,
    pub is_muted_speech_reported: bool,
    pub countdown: Countdown,
    pub is_cursor_shown: bool,
    pub is_click_shown: bool,
    pub is_shortcut_shown: bool,
    pub is_desktop_cleared: bool,
    pub automatic_stop: AutomaticStop,
    pub after_recording: AfterRecording,
    pub folder: PathBuf,
    pub last_region: Option<Region>,
}

impl Default for Video {
    fn default() -> Self {
        Self {
            size: Size::Lines1080,
            rate: Rate::Fps30,
            quality: Quality::Medium,
            bitrate: 20,
            compression: None,
            sound_bitrate: SoundBitrate::Kbit160,
            computer: Sound::usual(true),
            microphone: Sound::usual(false),
            camera: Camera {
                is_on: false,
                device: None,
                shape: Shape::Circle,
                size: CameraSize::Medium,
                is_mirrored: true,
                place: None,
            },
            is_muted_speech_reported: false,
            countdown: Countdown::Seconds3,
            is_cursor_shown: true,
            is_click_shown: false,
            is_shortcut_shown: false,
            is_desktop_cleared: false,
            automatic_stop: AutomaticStop::Never,
            after_recording: AfterRecording::View,
            folder: Self::usual_folder(),
            last_region: None,
        }
    }
}

impl Video {
    pub const LOWEST_BITRATE: u32 = 1;
    pub const HIGHEST_BITRATE: u32 = 150;

    pub fn mended<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let stored = Value::deserialize(deserializer)?;
        let usual = serde_json::to_value(Self::default()).map_err(D::Error::custom)?;
        let video = Self::deserialize(adopt(usual, "", stored)).map_err(D::Error::custom)?;
        Ok(video.in_range())
    }

    fn usual_folder() -> PathBuf {
        dirs::video_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default()
            .join(NAME)
    }

    fn in_range(mut self) -> Self {
        self.bitrate = self
            .bitrate
            .clamp(Self::LOWEST_BITRATE, Self::HIGHEST_BITRATE);
        self.computer.volume = self.computer.volume.min(Sound::LOUDEST);
        self.microphone.volume = self.microphone.volume.min(Sound::LOUDEST);
        if matches!(self.microphone.origin, Origin::Program { .. }) {
            self.microphone.origin = Origin::Usual;
        }
        self.camera.place = self.camera.place.map(|place| Place {
            x: place.x.clamp(0.0, 1.0),
            y: place.y.clamp(0.0, 1.0),
        });
        self.last_region = self.last_region.filter(Region::is_possible);
        if !self.folder.is_absolute() {
            self.folder = Self::usual_folder();
        }
        self
    }
}

fn nearest_number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    f64::deserialize(deserializer).map(|number| number as u32)
}

fn adopt(known: Value, place: &str, stored: Value) -> Value {
    match (known.pointer(place), stored) {
        (None, _) => known,
        (Some(Value::Object(_)), Value::Object(fields)) => {
            fields.into_iter().fold(known, |known, (name, value)| {
                adopt(known, &format!("{place}/{name}"), value)
            })
        }
        (Some(_), stored) => {
            let mut changed = known.clone();
            if let Some(value) = changed.pointer_mut(place) {
                *value = stored;
            }
            if Video::deserialize(&changed).is_ok() {
                changed
            } else {
                known
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::settings::{Format, Settings};

    fn read(video: &str) -> Video {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.json");
        fs::write(&file, format!(r#"{{"format":"Jpg","video":{video}}}"#)).unwrap();
        let settings = Settings::load(&file);
        assert_eq!(settings.format, Format::Jpg);
        settings.video
    }

    #[test]
    fn settings_from_before_the_video_are_still_read() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.json");
        fs::write(&file, r#"{"format":"Jpg","is_quiet":true}"#).unwrap();
        let settings = Settings::load(&file);
        assert_eq!(settings.format, Format::Jpg);
        assert!(settings.is_quiet);
        assert_eq!(settings.video, Video::default());
    }

    #[test]
    fn every_choice_comes_back_as_it_was_stored() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.json");
        let headset = Device {
            identity: "{0.0.1}.{headset}".to_owned(),
            name: "Микрофон гарнитуры".to_owned(),
        };
        let video = Video {
            size: Size::Original,
            rate: Rate::Fps144,
            quality: Quality::Own,
            bitrate: 47,
            compression: Some(Compression {
                codec: Codec::Av1,
                maker: Maker::Nvidia,
            }),
            sound_bitrate: SoundBitrate::Kbit192,
            computer: Sound {
                is_on: true,
                volume: 0,
                origin: Origin::Program {
                    file: PathBuf::from(r"C:\Player\player.exe"),
                    name: "Проигрыватель".to_owned(),
                },
            },
            microphone: Sound {
                is_on: true,
                volume: 200,
                origin: Origin::Device(headset.clone()),
            },
            camera: Camera {
                is_on: true,
                device: Some(headset),
                shape: Shape::Wide,
                size: CameraSize::Large,
                is_mirrored: false,
                place: Some(Place { x: 0.1, y: 0.9 }),
            },
            is_muted_speech_reported: true,
            countdown: Countdown::None,
            is_cursor_shown: false,
            is_click_shown: true,
            is_shortcut_shown: true,
            is_desktop_cleared: true,
            automatic_stop: AutomaticStop::Minutes30,
            after_recording: AfterRecording::Copy,
            folder: PathBuf::from(r"D:\Видео"),
            last_region: Some(Region(Bounds {
                x: -1920,
                y: 20,
                width: 1280,
                height: 720,
            })),
        };
        Settings::update(&file, |settings| settings.video = video.clone()).unwrap();
        assert_eq!(Settings::load(&file).video, video);
    }

    #[test]
    fn partial_choices_keep_the_usual_rest() {
        let video = read(r#"{"microphone":{"is_on":true},"camera":{"shape":"Square"}}"#);
        let mut expected = Video::default();
        expected.microphone.is_on = true;
        expected.camera.shape = Shape::Square;
        assert_eq!(video, expected);
    }

    #[test]
    fn damaged_choice_harms_neither_its_neighbours_nor_the_other_settings() {
        for damaged in ["7", "null", "[]", r#""text""#, "{}"] {
            assert_eq!(read(damaged), Video::default());
        }
        let video = read(
            r#"{
                "size":"Lines4320","rate":25,"quality":null,"bitrate":"fast","unknown":{"deep":1},
                "compression":{"codec":"H266","maker":"Amd"},"countdown":"Seconds5",
                "computer":{"is_on":"yes","volume":50,"origin":{"Device":{"name":"no identity"}}},
                "camera":5,"after_recording":"Copy","last_region":{"x":1}
            }"#,
        );
        let mut expected = Video {
            countdown: Countdown::Seconds5,
            after_recording: AfterRecording::Copy,
            ..Video::default()
        };
        expected.computer.volume = 50;
        assert_eq!(video, expected);
    }

    #[test]
    fn values_out_of_range_are_brought_into_it() {
        let video = read(
            r#"{
                "bitrate":900,"computer":{"volume":4000},
                "microphone":{"origin":{"Program":{"file":"a.exe","name":"a"}}},
                "camera":{"place":{"x":-4,"y":1e300}},"folder":"Videos",
                "last_region":{"x":0,"y":0,"width":2147483647,"height":200}
            }"#,
        );
        assert_eq!(video.bitrate, Video::HIGHEST_BITRATE);
        assert_eq!(video.computer.volume, Sound::LOUDEST);
        assert_eq!(video.microphone.origin, Origin::Usual);
        assert_eq!(video.camera.place, Some(Place { x: 0.0, y: 1.0 }));
        assert_eq!(video.folder, Video::usual_folder());
        assert_eq!(video.last_region, None);
        for (stored, bitrate, volume) in [
            ("0", Video::LOWEST_BITRATE, 0),
            ("-3", Video::LOWEST_BITRATE, 0),
            ("4294967296", Video::HIGHEST_BITRATE, Sound::LOUDEST),
            ("-1e300", Video::LOWEST_BITRATE, 0),
            ("1e300", Video::HIGHEST_BITRATE, Sound::LOUDEST),
        ] {
            let video = read(&format!(
                r#"{{"bitrate":{stored},"microphone":{{"volume":{stored}}}}}"#
            ));
            assert_eq!((video.bitrate, video.microphone.volume), (bitrate, volume));
        }
        for (width, is_kept) in [(-640, false), (0, false), (159, false), (160, true)] {
            let region = format!(r#"{{"x":-5,"y":0,"width":{width},"height":160}}"#);
            let video = read(&format!(r#"{{"last_region":{region}}}"#));
            assert_eq!(video.last_region.is_some(), is_kept);
        }
    }

    #[test]
    fn numbers_of_the_choices_are_those_of_the_lists() {
        assert_eq!(
            Size::ALL.map(Size::lines),
            [
                None,
                Some(2160),
                Some(1440),
                Some(1080),
                Some(900),
                Some(720),
                Some(540),
                Some(480),
                Some(360)
            ]
        );
        assert_eq!(
            Rate::ALL.map(Rate::frames),
            [10, 15, 20, 30, 60, 120, 144, 240]
        );
        assert_eq!(
            SoundBitrate::ALL.map(SoundBitrate::kilobits),
            [96, 128, 160, 192]
        );
        assert_eq!(Countdown::ALL.map(Countdown::seconds), [0, 3, 5, 10]);
        assert_eq!(
            AutomaticStop::ALL.map(AutomaticStop::minutes),
            [None, Some(15), Some(30), Some(60)]
        );
    }
}

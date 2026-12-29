pub mod video;

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT};

use crate::color::Color;
use crate::hotkey::Hotkey;
use crate::settings::video::Video;
use crate::shapes::Pen;
use crate::texts::{Language, Texts};
use crate::{NAME, files};

const DAMAGED_EXTENSION: &str = "json.bak";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    #[default]
    Png,
    Jpg,
}

impl Format {
    pub const ALL: [Self; 2] = [Self::Png, Self::Jpg];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpg => "JPG",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpg => "jpg",
        }
    }

    pub fn of(file: &Path) -> Option<Self> {
        match file.extension()?.to_str()?.to_lowercase().as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpg),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AfterShot {
    Edit,
    Copy,
    Save,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Region,
    Window,
    Screen,
    AllScreens,
    Scrolling,
}

impl Mode {
    pub const ALL: [Self; 5] = [
        Self::Region,
        Self::Window,
        Self::Screen,
        Self::AllScreens,
        Self::Scrolling,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Shoot(Mode),
    Record,
    RecordSame,
    Pause,
}

impl Action {
    pub const ALL: [Self; 8] = [
        Self::Shoot(Mode::Region),
        Self::Shoot(Mode::Window),
        Self::Shoot(Mode::Screen),
        Self::Shoot(Mode::AllScreens),
        Self::Shoot(Mode::Scrolling),
        Self::Record,
        Self::RecordSame,
        Self::Pause,
    ];
    const OF_VIDEO: [Self; 3] = [Self::Record, Self::RecordSame, Self::Pause];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    region: Option<Hotkey>,
    window: Option<Hotkey>,
    screen: Option<Hotkey>,
    all_screens: Option<Hotkey>,
    scrolling: Option<Hotkey>,
    record: Option<Hotkey>,
    record_same: Option<Hotkey>,
    pause: Option<Hotkey>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            region: Some(Hotkey::print_screen(0)),
            window: Some(Hotkey::print_screen(MOD_ALT)),
            screen: Some(Hotkey::print_screen(MOD_SHIFT)),
            all_screens: Some(Hotkey::print_screen(MOD_CONTROL)),
            scrolling: Some(Hotkey::print_screen(MOD_CONTROL | MOD_ALT)),
            record: Some(Hotkey::print_screen(MOD_CONTROL | MOD_SHIFT)),
            record_same: None,
            pause: None,
        }
    }
}

impl Hotkeys {
    pub const fn get(&self, action: Action) -> Option<Hotkey> {
        match action {
            Action::Shoot(Mode::Region) => self.region,
            Action::Shoot(Mode::Window) => self.window,
            Action::Shoot(Mode::Screen) => self.screen,
            Action::Shoot(Mode::AllScreens) => self.all_screens,
            Action::Shoot(Mode::Scrolling) => self.scrolling,
            Action::Record => self.record,
            Action::RecordSame => self.record_same,
            Action::Pause => self.pause,
        }
    }

    pub const fn set(&mut self, action: Action, hotkey: Option<Hotkey>) {
        let place = match action {
            Action::Shoot(Mode::Region) => &mut self.region,
            Action::Shoot(Mode::Window) => &mut self.window,
            Action::Shoot(Mode::Screen) => &mut self.screen,
            Action::Shoot(Mode::AllScreens) => &mut self.all_screens,
            Action::Shoot(Mode::Scrolling) => &mut self.scrolling,
            Action::Record => &mut self.record,
            Action::RecordSame => &mut self.record_same,
            Action::Pause => &mut self.pause,
        };
        *place = hotkey;
    }

    pub fn owner(&self, hotkey: Hotkey) -> Option<Action> {
        Action::ALL
            .into_iter()
            .find(|action| self.get(*action) == Some(hotkey))
    }

    fn leave_repeated_to_first_owner(&mut self) {
        for action in Action::OF_VIDEO {
            let owner = self.get(action).and_then(|hotkey| self.owner(hotkey));
            if owner.is_some_and(|owner| owner != action) {
                self.set(action, None);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub theme: Theme,
    pub format: Format,
    pub after_shot: AfterShot,
    #[serde(flatten)]
    pub pen: Pen,
    pub recent_colors: Vec<Color>,
    pub is_cursor_shown: bool,
    pub is_quiet: bool,
    pub hotkeys: Hotkeys,
    pub folder: PathBuf,
    pub file_name: String,
    #[serde(deserialize_with = "Video::mended")]
    pub video: Video,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::System,
            theme: Theme::System,
            format: Format::Png,
            after_shot: AfterShot::Edit,
            pen: Pen::default(),
            recent_colors: Vec::new(),
            is_cursor_shown: false,
            is_quiet: false,
            hotkeys: Hotkeys::default(),
            folder: dirs::picture_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_default()
                .join(NAME),
            file_name: Texts::of(Language::System).file_name_template.to_owned(),
            video: Video::default(),
        }
    }
}

impl Settings {
    pub fn file() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_default()
            .join(NAME)
            .join("settings.json")
    }

    pub fn load(file: &Path) -> Self {
        Self::read(file).unwrap_or_default()
    }

    pub fn update(file: &Path, change: impl FnOnce(&mut Self)) -> io::Result<Self> {
        let mut settings = match Self::read(file) {
            Ok(settings) => settings,
            Err(error) => match error.kind() {
                ErrorKind::NotFound => Self::default(),
                ErrorKind::InvalidData | ErrorKind::UnexpectedEof => {
                    fs::copy(file, file.with_extension(DAMAGED_EXTENSION))?;
                    Self::default()
                }
                _ => return Err(error),
            },
        };
        change(&mut settings);
        settings.save(file)?;
        Ok(settings)
    }

    pub fn forget(file: &Path) -> io::Result<()> {
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
            return Ok(());
        };
        let entries = match fs::read_dir(folder) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            entries => entries?,
        };
        let name = name.to_string_lossy();
        for entry in entries {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with(&*name) {
                fs::remove_file(entry.path())?;
            }
        }
        let _ = fs::remove_dir(folder);
        Ok(())
    }

    fn read(file: &Path) -> io::Result<Self> {
        let mut settings: Self = serde_json::from_slice(&fs::read(file)?)?;
        let thickness = settings.pen.thickness;
        settings.pen.thickness = thickness.clamp(Pen::THINNEST, Pen::THICKEST);
        settings.hotkeys.leave_repeated_to_first_owner();
        Ok(settings)
    }

    fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        files::replace(file, &serde_json::to_vec_pretty(self)?, |_| Ok(()))
    }

    pub fn set_language(&mut self, language: Language) {
        let is_usual_name = self.file_name == Texts::of(self.language).file_name_template;
        self.language = language;
        if is_usual_name {
            self.file_name = Texts::of(language).file_name_template.to_owned();
        }
    }

    pub fn opens_editor(&self) -> bool {
        self.after_shot == AfterShot::Edit && !self.is_quiet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_missing_damaged_and_partial_files() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("deep/settings.json");
        assert_eq!(Settings::load(&file), Settings::default());

        let changed = Settings::update(&file, |settings| settings.format = Format::Jpg).unwrap();
        assert_eq!(changed.format, Format::Jpg);
        assert_eq!(Settings::load(&file), changed);

        fs::write(&file, "{").unwrap();
        assert_eq!(Settings::load(&file), Settings::default());

        fs::write(
            &file,
            r#"{"hotkeys":{"region":"F9","screen":null},"thickness":900,"unknown":1}"#,
        )
        .unwrap();
        let partial = Settings::load(&file);
        assert_eq!(partial.hotkeys.region, "F9".parse().ok());
        assert_eq!(partial.hotkeys.screen, None);
        assert_eq!(partial.hotkeys.window, Hotkeys::default().window);
        assert_eq!(partial.pen.thickness, Pen::THICKEST);
        assert_eq!(partial.pen.color, Pen::default().color);
    }

    #[test]
    fn forgotten_settings_leave_nothing_behind() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("Screenshotix");
        let file = folder.join("settings.json");
        Settings::forget(&file).unwrap();
        Settings::update(&file, |_| {}).unwrap();
        fs::write(folder.join("settings.json.bak"), "{").unwrap();
        fs::write(folder.join("shot.png"), "shot").unwrap();
        Settings::forget(&file).unwrap();
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_file(folder.join("shot.png")).unwrap();
        Settings::forget(&file).unwrap();
        assert!(!folder.exists());
    }

    #[test]
    fn damaged_file_is_kept_aside_and_an_unreadable_one_is_not_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.json");
        let turn_quiet = |settings: &mut Settings| settings.is_quiet = true;
        for damaged in ["{", r#"{"theme":"Pink"}"#] {
            fs::write(&file, damaged).unwrap();
            assert!(Settings::update(&file, turn_quiet).unwrap().is_quiet);
            assert!(Settings::load(&file).is_quiet);
            let kept = file.with_extension(DAMAGED_EXTENSION);
            assert_eq!(fs::read_to_string(kept).unwrap(), damaged);
        }

        let unreadable = folder.path().join("folder.json");
        fs::create_dir(&unreadable).unwrap();
        assert!(Settings::update(&unreadable, |_| unreachable!()).is_err());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 3);
    }

    #[test]
    fn usual_file_name_follows_the_language() {
        let mut settings = Settings::default();
        for (language, expected) in [
            (Language::Russian, "{имя} - {дата} - {время}"),
            (Language::English, "{name} - {date} - {time}"),
        ] {
            settings.set_language(language);
            assert_eq!(settings.language, language);
            assert_eq!(settings.file_name, expected);
        }
        settings.file_name = "Чек {дата}".to_owned();
        settings.set_language(Language::Russian);
        assert_eq!(settings.file_name, "Чек {дата}");
    }

    #[test]
    fn quiet_mode_never_opens_the_editor() {
        let mut settings = Settings::default();
        assert!(settings.opens_editor());
        settings.is_quiet = true;
        assert!(!settings.opens_editor());
    }

    #[test]
    fn default_hotkeys_differ() {
        let hotkeys = Hotkeys::default();
        for action in Mode::ALL
            .map(Action::Shoot)
            .into_iter()
            .chain([Action::Record])
        {
            assert_eq!(hotkeys.owner(hotkeys.get(action).unwrap()), Some(action));
        }
        assert_eq!(
            hotkeys.get(Action::Record),
            "Ctrl+Shift+PrtScr".parse().ok()
        );
        assert_eq!(hotkeys.get(Action::RecordSame), None);
        assert_eq!(hotkeys.get(Action::Pause), None);
    }

    #[test]
    fn every_action_keeps_its_own_hotkey() {
        let mut hotkeys = Hotkeys::default();
        for (number, action) in (1..).zip(Action::ALL) {
            hotkeys.set(action, format!("F{number}").parse().ok());
        }
        for (number, action) in (1..).zip(Action::ALL) {
            let hotkey = format!("F{number}").parse().unwrap();
            assert_eq!(hotkeys.get(action), Some(hotkey));
            assert_eq!(hotkeys.owner(hotkey), Some(action));
        }
    }

    #[test]
    fn video_hotkeys_of_old_files_give_way_to_the_ones_of_the_user() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.json");
        let read = |hotkeys: &str| {
            fs::write(&file, format!(r#"{{"hotkeys":{hotkeys}}}"#)).unwrap();
            Settings::load(&file).hotkeys
        };
        let usual = Hotkeys::default();
        assert_eq!(read(r#"{"region":"F9"}"#).record, usual.record);

        let taken = read(r#"{"window":"Ctrl+Shift+PrtScr"}"#);
        assert_eq!(taken.window, usual.record);
        assert_eq!(taken.record, None);

        let repeated = read(r#"{"record":"F7","record_same":"F7","pause":"PrtScr"}"#);
        assert_eq!(repeated.record, "F7".parse().ok());
        assert_eq!((repeated.record_same, repeated.pause), (None, None));
        assert_eq!(repeated.region, usual.region);
    }
}

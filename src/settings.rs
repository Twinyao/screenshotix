use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT};

use crate::color::Color;
use crate::hotkey::Hotkey;
use crate::layout::Tool;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FirstTool {
    Arrow,
    Move,
    Last,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    region: Hotkey,
    window: Hotkey,
    screen: Hotkey,
    all_screens: Hotkey,
    scrolling: Hotkey,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            region: Hotkey::print_screen(0),
            window: Hotkey::print_screen(MOD_ALT),
            screen: Hotkey::print_screen(MOD_SHIFT),
            all_screens: Hotkey::print_screen(MOD_CONTROL),
            scrolling: Hotkey::print_screen(MOD_CONTROL | MOD_ALT),
        }
    }
}

impl Hotkeys {
    pub const fn get(&self, mode: Mode) -> Hotkey {
        match mode {
            Mode::Region => self.region,
            Mode::Window => self.window,
            Mode::Screen => self.screen,
            Mode::AllScreens => self.all_screens,
            Mode::Scrolling => self.scrolling,
        }
    }

    pub const fn set(&mut self, mode: Mode, hotkey: Hotkey) {
        let place = match mode {
            Mode::Region => &mut self.region,
            Mode::Window => &mut self.window,
            Mode::Screen => &mut self.screen,
            Mode::AllScreens => &mut self.all_screens,
            Mode::Scrolling => &mut self.scrolling,
        };
        *place = hotkey;
    }

    pub fn owner(&self, hotkey: Hotkey) -> Option<Mode> {
        Mode::ALL.into_iter().find(|mode| self.get(*mode) == hotkey)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub theme: Theme,
    pub format: Format,
    pub after_shot: AfterShot,
    pub first_tool: FirstTool,
    pub last_tool: Tool,
    #[serde(flatten)]
    pub pen: Pen,
    pub recent_colors: Vec<Color>,
    pub is_cursor_shown: bool,
    pub is_quiet: bool,
    pub is_gaming: bool,
    pub hotkeys: Hotkeys,
    pub folder: PathBuf,
    pub file_name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::System,
            theme: Theme::System,
            format: Format::Png,
            after_shot: AfterShot::Edit,
            first_tool: FirstTool::Arrow,
            last_tool: Tool::Arrow,
            pen: Pen::default(),
            recent_colors: Vec::new(),
            is_cursor_shown: false,
            is_quiet: false,
            is_gaming: false,
            hotkeys: Hotkeys::default(),
            folder: dirs::picture_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_default()
                .join(NAME),
            file_name: Texts::of(Language::System).file_name_template.to_owned(),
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

    fn read(file: &Path) -> io::Result<Self> {
        let mut settings: Self = serde_json::from_slice(&fs::read(file)?)?;
        let thickness = settings.pen.thickness;
        settings.pen.thickness = thickness.clamp(Pen::THINNEST, Pen::THICKEST);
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

    pub const fn starting_tool(&self) -> Tool {
        match self.first_tool {
            FirstTool::Arrow => Tool::Arrow,
            FirstTool::Move => Tool::Move,
            FirstTool::Last => self.last_tool,
        }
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
            r#"{"hotkeys":{"region":"F9"},"thickness":900,"unknown":1}"#,
        )
        .unwrap();
        let partial = Settings::load(&file);
        assert_eq!(partial.hotkeys.region.to_string(), "F9");
        assert_eq!(partial.hotkeys.window, Hotkeys::default().window);
        assert_eq!(partial.pen.thickness, Pen::THICKEST);
        assert_eq!(partial.pen.color, Pen::default().color);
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
    fn default_hotkeys_differ() {
        let hotkeys = Hotkeys::default();
        for mode in Mode::ALL {
            assert_eq!(hotkeys.owner(hotkeys.get(mode)), Some(mode));
        }
    }
}

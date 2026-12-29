use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{fs, io};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_FILENAME_EXCED_RANGE, ERROR_INVALID_NAME, FILETIME,
    MAX_PATH, SYSTEMTIME,
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING,
    ILCreateFromPathW, ILFree, SHFILEOPSTRUCTW, SHFileOperationW, SHOpenFolderAndSelectItems,
};

use crate::picture::Picture;
use crate::settings::{Format, Settings};
use crate::win::{self, wide};
use crate::{codec, files};

const FORBIDDEN: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
const LONGEST_NAME: usize = 150;
const LONGEST_TITLE: usize = 100;
const LONGEST_PATH: usize = MAX_PATH as usize - " (999).png\0".len();
const SEPARATORS: [char; 6] = [' ', '-', '–', '—', '·', ','];
const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
const PORTS: [&str; 2] = ["COM", "LPT"];
const FALLBACK_NAME: &str = "screenshot";
const TICKS_PER_SECOND: u64 = 10_000_000;
const SECONDS_BEFORE_UNIX: u64 = 11_644_473_600;
const BIN_CANCELLED: i32 = 0x75;
const BIN_ACCESS_DENIED: i32 = 0x78;
const BIN_PATH_TOO_LONG: i32 = 0x79;
const BIN_INVALID_NAME: i32 = 0x7C;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment {
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
}

impl Moment {
    pub fn now() -> Self {
        let mut time = SYSTEMTIME::default();
        unsafe { GetLocalTime(&raw mut time) };
        Self::from(&time)
    }

    pub fn date(&self) -> String {
        format!("{:02}.{:02}.{:04}", self.day, self.month, self.year)
    }

    fn time(&self) -> String {
        format!("{:02}-{:02}-{:02}", self.hour, self.minute, self.second)
    }

    pub fn clock(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    pub fn of(time: SystemTime) -> Option<Self> {
        let since = time.duration_since(UNIX_EPOCH).ok()?;
        let ticks = (since.as_secs() + SECONDS_BEFORE_UNIX) * TICKS_PER_SECOND;
        let file_time = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let (mut universal, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        let is_known = unsafe {
            FileTimeToSystemTime(&raw const file_time, &raw mut universal) != 0
                && SystemTimeToTzSpecificLocalTime(null(), &raw const universal, &raw mut local)
                    != 0
        };
        is_known.then(|| Self::from(&local))
    }
}

pub(crate) fn system_time(time: &FILETIME) -> SystemTime {
    let ticks = u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    let seconds = (ticks / TICKS_PER_SECOND).saturating_sub(SECONDS_BEFORE_UNIX);
    UNIX_EPOCH + Duration::from_secs(seconds)
}

impl From<&SYSTEMTIME> for Moment {
    fn from(time: &SYSTEMTIME) -> Self {
        Self {
            year: time.wYear,
            month: time.wMonth,
            day: time.wDay,
            hour: time.wHour,
            minute: time.wMinute,
            second: time.wSecond,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shot {
    pub file: PathBuf,
    pub name: String,
    pub title: String,
    pub changed: SystemTime,
}

pub fn file_name(template: &str, title: &str, moment: &Moment) -> String {
    let name: String = template
        .replace("{дата}", "{date}")
        .replace("{время}", "{time}")
        .replace("{имя}", "{name}")
        .replace("{date}", &moment.date())
        .replace("{time}", &moment.time())
        .replace("{name}", &short_title(title))
        .chars()
        .filter(|symbol| !is_forbidden(*symbol))
        .take(LONGEST_NAME)
        .collect();
    let name = name.trim().trim_end_matches('.');
    if name.is_empty() {
        FALLBACK_NAME.to_owned()
    } else if is_device(name) {
        format!("_{name}")
    } else {
        name.to_owned()
    }
}

fn is_device(name: &str) -> bool {
    let start = name.split('.').next().unwrap_or_default();
    let start = start.trim_end().to_uppercase();
    let is_port = |port: &&str| {
        start
            .strip_prefix(*port)
            .is_some_and(|number| matches!(number.as_bytes(), [b'0'..=b'9']))
    };
    DEVICES.contains(&start.as_str()) || PORTS.iter().any(is_port)
}

fn short_title(title: &str) -> String {
    let title = title.replace('|', "-");
    let words: Vec<&str> = title
        .split(|symbol: char| symbol.is_whitespace() || is_forbidden(symbol))
        .filter(|word| !word.is_empty())
        .skip_while(|word| !word.contains(char::is_alphanumeric))
        .collect();
    let title = words.join(" ");
    if title.is_empty() {
        return FALLBACK_NAME.to_owned();
    }
    let Some((end, _)) = title.char_indices().nth(LONGEST_TITLE) else {
        return title;
    };
    let start = &title[..end];
    let start = start.rsplit_once(' ').map_or(start, |(start, _)| start);
    start.trim_end_matches(SEPARATORS).to_owned()
}

fn is_forbidden(symbol: char) -> bool {
    let is_invisible = matches!(
        symbol,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
    );
    is_invisible || symbol.is_control() || FORBIDDEN.contains(&symbol)
}

pub fn save(
    picture: &Picture,
    title: &str,
    settings: &Settings,
    format: Format,
) -> io::Result<PathBuf> {
    let bytes = codec::encode(picture, format).map_err(io::Error::other)?;
    fs::create_dir_all(&settings.folder)?;
    let name = file_name(&settings.file_name, title, &Moment::now());
    let room = LONGEST_PATH.saturating_sub(wide(&settings.folder).len());
    create(&settings.folder, shortened(&name, room), format, &bytes)
}

pub fn save_edited(picture: &Picture, file: &Path, format: Format) -> io::Result<PathBuf> {
    let bytes = codec::encode(picture, format).map_err(io::Error::other)?;
    if Format::of(file) == Some(format) && files::replace(file, &bytes, move_to_bin).is_ok() {
        return Ok(file.to_owned());
    }
    let folder = file.parent().unwrap_or(Path::new(""));
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    create(folder, &name, format, &bytes)
}

fn without_time(name: &str) -> String {
    let words: Vec<&str> = name.split(' ').filter(|word| !is_time(word)).collect();
    let title = words.join(" ");
    let title = title.trim_matches(SEPARATORS);
    let title = if title.is_empty() { name } else { title };
    title.to_owned()
}

fn is_time(word: &str) -> bool {
    let is_number =
        |part: &str| part.len() == 2 && part.bytes().all(|digit| digit.is_ascii_digit());
    word.split('-').count() == 3 && word.split('-').all(is_number)
}

fn shortened(name: &str, room: usize) -> &str {
    let mut length = 0;
    let end = name.char_indices().find(|(_, symbol)| {
        length += symbol.len_utf16();
        length > room
    });
    end.map_or(name, |(end, _)| name[..end].trim_end())
}

fn create(folder: &Path, name: &str, format: Format, bytes: &[u8]) -> io::Result<PathBuf> {
    let mut number = 1_u32;
    loop {
        let suffix = if number == 1 {
            String::new()
        } else {
            format!(" ({number})")
        };
        let file = folder.join(format!("{name}{suffix}.{}", format.extension()));
        match fs::File::create_new(&file) {
            Ok(mut created) => {
                let result = created.write_all(bytes);
                drop(created);
                if result.is_err() {
                    let _ = fs::remove_file(&file);
                }
                return result.map(|()| file);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

pub fn shots(folder: &Path) -> Vec<Shot> {
    let mut shots: Vec<Shot> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let file = entry.path();
            Format::of(&file)?;
            let details = entry.metadata().ok().filter(fs::Metadata::is_file)?;
            let name = file.file_stem()?.to_string_lossy().into_owned();
            Some(Shot {
                title: without_time(&name),
                name,
                changed: details.modified().ok()?,
                file,
            })
        })
        .collect();
    shots.sort_by(|first, second| {
        second
            .changed
            .cmp(&first.changed)
            .then_with(|| second.name.cmp(&first.name))
    });
    shots
}

pub fn name_of(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

pub fn show_in_folder(file: &Path) -> io::Result<()> {
    win::start_com();
    fs::metadata(file)?;
    let path = wide(file);
    let result = unsafe {
        let item = ILCreateFromPathW(path.as_ptr());
        let result = SHOpenFolderAndSelectItems(item, 0, null(), 0);
        ILFree(item);
        result
    };
    windows_core::HRESULT(result).ok().map_err(io::Error::other)
}

pub fn move_to_bin(file: &Path) -> io::Result<()> {
    let mut names = wide(file);
    names.push(0);
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: names.as_ptr(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING) as u16,
        ..Default::default()
    };
    let code = match unsafe { SHFileOperationW(&raw mut operation) } {
        0 if operation.fAnyOperationsAborted == 0 => return Ok(()),
        0 | BIN_CANCELLED => ERROR_CANCELLED as i32,
        BIN_ACCESS_DENIED => ERROR_ACCESS_DENIED as i32,
        BIN_PATH_TOO_LONG => ERROR_FILENAME_EXCED_RANGE as i32,
        BIN_INVALID_NAME => ERROR_INVALID_NAME as i32,
        other => other,
    };
    Err(io::Error::from_raw_os_error(code))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const MOMENT: Moment = Moment {
        year: 2026,
        month: 12,
        day: 3,
        hour: 4,
        minute: 5,
        second: 6,
    };

    #[test]
    fn name_follows_the_template() {
        for (template, expected) in [
            ("{имя} - {дата} - {время}", "Почта - 03.12.2026 - 04-05-06"),
            ("Чек {date} {name}", "Чек 03.12.2026 Почта"),
            (r"a/b\c:d*", "abcd"),
            (" .. ", FALLBACK_NAME),
        ] {
            assert_eq!(file_name(template, "Почта", &MOMENT), expected);
        }
    }

    #[test]
    fn title_of_the_shot_goes_without_the_time() {
        for (template, expected) in [
            ("{имя} - {дата} - {время}", "Почта - 03.12.2026"),
            ("{время} {имя}", "Почта"),
            ("{имя} {время} {дата}", "Почта 03.12.2026"),
            ("{время}", "04-05-06"),
            ("Отчёт 2026-12-03", "Отчёт 2026-12-03"),
        ] {
            let name = file_name(template, "Почта", &MOMENT);
            assert_eq!(without_time(&name), expected);
        }
    }

    #[test]
    fn title_of_the_window_becomes_a_tidy_name() {
        for (title, expected) in [
            ("● main.rs - Code", "main.rs - Code"),
            ("Чат | Microsoft\u{200B} Teams", "Чат - Microsoft Teams"),
            (r"C:\Users\Admin", "C Users Admin"),
            ("{дата} {name}", "{дата} {name}"),
            ("✳", FALLBACK_NAME),
        ] {
            assert_eq!(file_name("{имя}", title, &MOMENT), expected);
        }
        let long = "слово - ".repeat(40);
        let name = file_name("{имя} {время}", &long, &MOMENT);
        assert!(name.ends_with("- слово 04-05-06"), "{name}");
        assert!(name.chars().count() <= LONGEST_TITLE + 9);
        let name = file_name("{имя}", &"а".repeat(300), &MOMENT);
        assert_eq!(name.chars().count(), LONGEST_TITLE);
    }

    #[test]
    fn name_of_a_device_is_changed() {
        for (title, expected) in [
            ("CON", "_CON"),
            ("nul", "_nul"),
            ("Com1.txt", "_Com1.txt"),
            ("Console", "Console"),
            ("COM", "COM"),
            ("COM10", "COM10"),
        ] {
            assert_eq!(file_name("{имя}", title, &MOMENT), expected);
        }
    }

    #[test]
    fn repeated_name_does_not_replace_the_shot() {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings {
            folder: folder.path().join("new"),
            file_name: "same".to_owned(),
            ..Settings::default()
        };
        let picture = Picture::new(2, 2, Vec::new());
        let files: Vec<PathBuf> = [Format::Png, Format::Png, Format::Jpg]
            .map(|format| save(&picture, "", &settings, format).unwrap())
            .into();
        let names: Vec<_> = files.iter().map(|file| file.file_name().unwrap()).collect();
        assert_eq!(names, ["same.png", "same (2).png", "same.jpg"]);
        fs::write(settings.folder.join("notes.txt"), "").unwrap();
        assert_eq!(shots(&settings.folder).len(), 3);
    }

    #[test]
    fn long_folder_leaves_less_room_for_the_name() {
        let folder = tempfile::tempdir().unwrap();
        let picture = Picture::new(2, 2, Vec::new());
        let settings = Settings {
            folder: folder.path().join("f".repeat(120)),
            file_name: "😀".repeat(100),
            ..Settings::default()
        };
        for _ in 0..2 {
            let file = save(&picture, "", &settings, Format::Png).unwrap();
            assert!(wide(&file).len() <= 260, "{}", file.display());
            codec::open(&file).unwrap();
        }
        assert_eq!(shortened("one 😀 two", 5), "one");
        assert_eq!(shortened("one 😀 two", 6), "one 😀");
        assert_eq!(shortened("one", 3), "one");
    }

    #[test]
    fn missing_folder_has_no_shots() {
        assert!(shots(Path::new("Z:/no such folder")).is_empty());
    }

    #[test]
    fn file_time_becomes_local_time() {
        let before = SystemTime::now() - Duration::from_secs(1);
        let now = Moment::now();
        assert!(Moment::of(before).unwrap() <= now);
        assert!(now <= Moment::of(SystemTime::now()).unwrap());
    }

    #[test]
    fn edited_shot_is_saved_beside_when_the_old_one_cannot_be_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let name = "f".repeat(246);
        let file = folder.path().join(format!("{name}.png"));
        fs::write(&file, "old").unwrap();
        let picture = Picture::new(2, 2, Vec::new());
        let saved = save_edited(&picture, &file, Format::Png).unwrap();
        assert_eq!(saved, folder.path().join(format!("{name} (2).png")));
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
    }

    #[test]
    fn edited_shot_in_another_format_is_a_new_file_beside() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("shot.png");
        fs::write(&file, "old").unwrap();
        let picture = Picture::new(2, 2, Vec::new());
        let saved = save_edited(&picture, &file, Format::Jpg).unwrap();
        assert_eq!(saved, folder.path().join("shot.jpg"));
        assert_eq!(fs::read(&file).unwrap(), b"old");
    }
}

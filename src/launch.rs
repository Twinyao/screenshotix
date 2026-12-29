use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::{env, io};

use windows_sys::Win32::Foundation::MAX_PATH;
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

use crate::pages::Page;
use crate::recording::Subject;
use crate::win;

pub const BACKGROUND_ARGUMENT: &str = "--background";
const WINDOW_ARGUMENT: &str = "--window";
const EDIT_ARGUMENT: &str = "--edit";
const RECORD_ARGUMENT: &str = "--record";
const PROBE_ARGUMENT: &str = "--probe";
const UPDATED_ARGUMENT: &str = "--updated";
pub const UNINSTALL_ARGUMENT: &str = "--uninstall";
const CLEAN_ARGUMENT: &str = "--clean";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    Usual,
    Background,
    Window(Page),
    Edit(PathBuf),
    Record(Subject),
    Probe,
    Updated,
    Uninstall,
    Clean(PathBuf),
}

impl Launch {
    pub fn of(arguments: &[OsString]) -> Self {
        match arguments {
            [name] if name == BACKGROUND_ARGUMENT => Self::Background,
            [name, page] if name == WINDOW_ARGUMENT => {
                let page = page.to_str().and_then(Page::from_name);
                Self::Window(page.unwrap_or(Page::Capture))
            }
            [name, file] if name == EDIT_ARGUMENT => Self::Edit(file.into()),
            [name, subject] if name == RECORD_ARGUMENT => {
                let subject = subject.to_str().and_then(Subject::from_name);
                Self::Record(subject.unwrap_or(Subject::Region))
            }
            [name] if name == PROBE_ARGUMENT => Self::Probe,
            [name] if name == UPDATED_ARGUMENT => Self::Updated,
            [name] if name == UNINSTALL_ARGUMENT => Self::Uninstall,
            [name, file] if name == CLEAN_ARGUMENT => Self::Clean(file.into()),
            _ => Self::Usual,
        }
    }

    pub fn start(&self) -> io::Result<Child> {
        self.start_from(&env::current_exe()?)
    }

    pub fn start_from(&self, program: &Path) -> io::Result<Child> {
        Command::new(program).args(self.arguments()).spawn()
    }

    fn arguments(&self) -> Vec<OsString> {
        match self {
            Self::Usual => Vec::new(),
            Self::Background => vec![BACKGROUND_ARGUMENT.into()],
            Self::Window(page) => vec![WINDOW_ARGUMENT.into(), page.name().into()],
            Self::Edit(file) => vec![EDIT_ARGUMENT.into(), file.into()],
            Self::Record(subject) => vec![RECORD_ARGUMENT.into(), subject.name().into()],
            Self::Probe => vec![PROBE_ARGUMENT.into()],
            Self::Updated => vec![UPDATED_ARGUMENT.into()],
            Self::Uninstall => vec![UNINSTALL_ARGUMENT.into()],
            Self::Clean(file) => vec![CLEAN_ARGUMENT.into(), file.into()],
        }
    }
}

pub fn windows_folder() -> PathBuf {
    let mut folder = [0; MAX_PATH as usize];
    unsafe { GetSystemWindowsDirectoryW(folder.as_mut_ptr(), MAX_PATH) };
    win::from_wide(&folder).into()
}

pub fn open_page(address: &str) -> io::Result<Child> {
    Command::new(windows_folder().join("explorer.exe"))
        .arg(address)
        .spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn started_copy_understands_its_arguments() {
        for launch in [
            Launch::Usual,
            Launch::Background,
            Launch::Window(Page::History),
            Launch::Window(Page::About),
            Launch::Edit(PathBuf::from(r"C:\Мои снимки\1 (2).png")),
            Launch::Record(Subject::Region),
            Launch::Record(Subject::Window),
            Launch::Record(Subject::Screen),
            Launch::Record(Subject::Same),
            Launch::Probe,
            Launch::Updated,
            Launch::Uninstall,
            Launch::Clean(PathBuf::from(r"C:\Temp\screenshotix-1.exe")),
        ] {
            assert_eq!(Launch::of(&launch.arguments()), launch);
        }
        let unknown = ["--window", "nothing"].map(OsString::from);
        assert_eq!(Launch::of(&unknown), Launch::Window(Page::Capture));
        let unknown = ["--record", "nothing"].map(OsString::from);
        assert_eq!(Launch::of(&unknown), Launch::Record(Subject::Region));
        assert_eq!(Launch::of(&["--help".into()]), Launch::Usual);
    }
}

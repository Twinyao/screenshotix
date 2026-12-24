use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::{env, io};

use crate::pages::Page;

pub const BACKGROUND_ARGUMENT: &str = "--background";
const WINDOW_ARGUMENT: &str = "--window";
const EDIT_ARGUMENT: &str = "--edit";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    Usual,
    Background,
    Window(Page),
    Edit(PathBuf),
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
            _ => Self::Usual,
        }
    }

    pub fn start(&self) -> io::Result<Child> {
        Command::new(env::current_exe()?)
            .args(self.arguments())
            .spawn()
    }

    fn arguments(&self) -> Vec<OsString> {
        match self {
            Self::Usual => Vec::new(),
            Self::Background => vec![BACKGROUND_ARGUMENT.into()],
            Self::Window(page) => vec![WINDOW_ARGUMENT.into(), page.name().into()],
            Self::Edit(file) => vec![EDIT_ARGUMENT.into(), file.into()],
        }
    }
}

pub fn open_page(address: &str) -> io::Result<Child> {
    let windows = env::var_os("WINDIR").unwrap_or_default();
    Command::new(Path::new(&windows).join("explorer.exe"))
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
        ] {
            assert_eq!(Launch::of(&launch.arguments()), launch);
        }
        let unknown = ["--window", "nothing"].map(OsString::from);
        assert_eq!(Launch::of(&unknown), Launch::Window(Page::Capture));
        assert_eq!(Launch::of(&["--help".into()]), Launch::Usual);
    }
}

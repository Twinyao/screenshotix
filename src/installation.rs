use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile,
};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_ProgramFiles, FOLDERID_PublicDesktop, IShellLinkW,
    KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows_core::{GUID, HSTRING, Interface};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE_FLAG_INHERIT, SetHandleInformation, WIN32_ERROR,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_DELETE, FILE_SHARE_READ,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, REG_DWORD, REG_SZ, RegDeleteTreeW, RegSetKeyValueW,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::launch::{Launch, UNINSTALL_ARGUMENT, windows_folder};
use crate::settings::Settings;
use crate::update::{self, VERSION};
use crate::win::{self, wide};
use crate::{NAME, autostart};

const PROGRAM_FILE: &str = "screenshotix.exe";
const LEFTOVER_FILES: [&str; 2] = ["screenshotix.new.exe", "screenshotix.old.exe"];
const PROGRAMS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const PUBLISHER: &str = "Twinyao";
const PAGE: &str = "https://github.com/Twinyao/screenshotix";
const CHUNK_SIZE: usize = 64 * 1024;
const REPLACING_LIMIT: Duration = Duration::from_secs(5);
const CLEANING_LIMIT: Duration = Duration::from_secs(20);
const REPLACING_POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
pub struct Shortcuts {
    pub is_in_menu: bool,
    pub is_on_desktop: bool,
}

pub struct Installation {
    folder: PathBuf,
    menu_shortcut: PathBuf,
    desktop_shortcut: PathBuf,
    registry: HKEY,
}

impl Installation {
    pub fn standard() -> io::Result<Self> {
        let shortcut = format!("{NAME}.lnk");
        Ok(Self {
            folder: known_folder(&FOLDERID_ProgramFiles)?.join(NAME),
            menu_shortcut: known_folder(&FOLDERID_CommonPrograms)?.join(&shortcut),
            desktop_shortcut: known_folder(&FOLDERID_PublicDesktop)?.join(&shortcut),
            registry: HKEY_LOCAL_MACHINE,
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn program(&self) -> PathBuf {
        self.folder.join(PROGRAM_FILE)
    }

    pub fn install(
        &self,
        source: &Path,
        shortcuts: Shortcuts,
        go_on: impl FnMut(usize) -> bool,
    ) -> io::Result<()> {
        let program = self.program();
        let next = program.with_extension("new.exe");
        fs::create_dir_all(&self.folder)?;
        let result = copy(source, &next, go_on).and_then(|()| {
            update::close_running();
            replace(&next, &program)
        });
        if result.is_err() {
            let _ = fs::remove_file(&next);
            let _ = fs::remove_dir(&self.folder);
            return result;
        }
        self.place_shortcut(&self.menu_shortcut, shortcuts.is_in_menu)?;
        self.place_shortcut(&self.desktop_shortcut, shortcuts.is_on_desktop)?;
        self.register(fs::metadata(&program)?.len())
    }

    pub fn uninstall(&self) -> io::Result<PathBuf> {
        update::close_running();
        autostart::set(false, &self.program())?;
        remove_if_exists(&self.menu_shortcut)?;
        remove_if_exists(&self.desktop_shortcut)?;
        Settings::forget(&Settings::file())?;
        let moved = self.remove_files()?;
        let is_absent = [ERROR_SUCCESS, ERROR_FILE_NOT_FOUND];
        let code = unsafe { RegDeleteTreeW(self.registry, wide(entry()).as_ptr()) };
        if !is_absent.contains(&code) {
            check_code(code)?;
        }
        Ok(moved)
    }

    pub fn refresh_entry(&self) -> io::Result<()> {
        let program = env::current_exe()?;
        if program != self.program() {
            return Ok(());
        }
        self.register(fs::metadata(&program)?.len())
    }

    fn remove_files(&self) -> io::Result<PathBuf> {
        for name in LEFTOVER_FILES {
            remove_if_exists(&self.folder.join(name))?;
        }
        let program = self.program();
        let moved = env::temp_dir().join(format!("screenshotix-{}.exe", process::id()));
        if fs::rename(&program, &moved).is_err() {
            return Ok(program);
        }
        let _ = fs::remove_dir(&self.folder);
        Ok(moved)
    }

    fn place_shortcut(&self, shortcut: &Path, is_wanted: bool) -> io::Result<()> {
        if !is_wanted {
            return remove_if_exists(shortcut);
        }
        win::start_com();
        let program = self.program();
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(program.as_path()))?;
            link.SetWorkingDirectory(&HSTRING::from(self.folder.as_path()))?;
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(shortcut), true)?;
        }
        Ok(())
    }

    fn register(&self, size: u64) -> io::Result<()> {
        let program = self.program().display().to_string();
        let removal = format!("\"{program}\" {UNINSTALL_ARGUMENT}");
        let folder = self.folder.display().to_string();
        for (name, value) in [
            ("DisplayName", NAME),
            ("DisplayVersion", VERSION),
            ("DisplayIcon", &program),
            ("Publisher", PUBLISHER),
            ("URLInfoAbout", PAGE),
            ("InstallLocation", &folder),
            ("UninstallString", &removal),
        ] {
            let value: Vec<u8> = wide(value).into_iter().flat_map(u16::to_le_bytes).collect();
            self.write(name, REG_SZ, &value)?;
        }
        for (name, value) in [
            ("EstimatedSize", (size / 1024) as u32),
            ("NoModify", 1),
            ("NoRepair", 1),
        ] {
            self.write(name, REG_DWORD, &value.to_le_bytes())?;
        }
        Ok(())
    }

    fn write(&self, name: &str, kind: u32, value: &[u8]) -> io::Result<()> {
        check_code(unsafe {
            RegSetKeyValueW(
                self.registry,
                wide(entry()).as_ptr(),
                wide(name).as_ptr(),
                kind,
                value.as_ptr().cast(),
                value.len() as u32,
            )
        })
    }
}

fn entry() -> String {
    format!(r"{PROGRAMS_KEY}\{NAME}")
}

fn copy(source: &Path, target: &Path, mut go_on: impl FnMut(usize) -> bool) -> io::Result<()> {
    let mut reader = fs::File::open(source)?;
    let mut writer = fs::File::create(target)?;
    let whole = reader.metadata()?.len() as usize;
    let mut chunk = vec![0; CHUNK_SIZE];
    let mut copied = 0;
    loop {
        let length = reader.read(&mut chunk)?;
        if length == 0 {
            return writer.sync_all();
        }
        writer.write_all(&chunk[..length])?;
        copied += length;
        if !go_on((copied * 100).checked_div(whole).unwrap_or(0)) {
            return Err(io::ErrorKind::Interrupted.into());
        }
    }
}

fn replace(next: &Path, program: &Path) -> io::Result<()> {
    let end = Instant::now() + REPLACING_LIMIT;
    loop {
        let result = fs::rename(next, program);
        if result.is_ok() || Instant::now() > end {
            return result;
        }
        thread::sleep(REPLACING_POLL);
    }
}

fn remove_if_exists(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub fn remove_after_exit(program: &Path) -> io::Result<()> {
    let cleaner = env::temp_dir().join(format!("screenshotix-{}-cleaner.exe", process::id()));
    fs::copy(program, &cleaner)?;
    let vanishing = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(&cleaner)?;
    let handle = vanishing.as_raw_handle();
    let is_inherited =
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
    win::check(is_inherited != 0)?;
    Launch::Clean(program.into()).start_from(&cleaner).map(drop)
}

pub fn clean(program: &Path) -> io::Result<()> {
    let end = Instant::now() + CLEANING_LIMIT;
    while let Err(error) = remove_if_exists(program) {
        if Instant::now() > end {
            return Err(error);
        }
        thread::sleep(REPLACING_POLL);
    }
    if let Some(folder) = program.parent()
        && folder.ends_with(NAME)
    {
        let _ = fs::remove_dir(folder);
    }
    hold_inherited_handles()
}

fn hold_inherited_handles() -> io::Result<()> {
    Command::new(windows_folder().join(r"System32\PING.EXE"))
        .args(["-n", "3", "127.0.0.1"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(drop)
}

fn check_code(code: WIN32_ERROR) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        return Ok(());
    }
    Err(io::Error::from_raw_os_error(code as i32))
}

fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let folder = HSTRING::from_wide(path.as_wide()).to_os_string();
        CoTaskMemFree(Some(path.as_ptr().cast()));
        Ok(folder.into())
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};

    use super::*;

    fn text_in_registry(name: &str) -> Option<String> {
        let mut text = [0_u16; 512];
        let mut size = size_of_val(&text) as u32;
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(entry()).as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                text.as_mut_ptr().cast(),
                &raw mut size,
            )
        };
        (code == ERROR_SUCCESS).then(|| win::from_wide(&text))
    }

    #[test]
    fn program_is_copied_with_a_shortcut_and_an_entry_in_the_list() {
        let home = tempfile::tempdir().unwrap();
        let source = home.path().join("screenshotix-setup.exe");
        let bytes = vec![7; 3 * CHUNK_SIZE + 5];
        fs::write(&source, &bytes).unwrap();
        let place = Installation {
            folder: home.path().join("Program Files").join(NAME),
            menu_shortcut: home.path().join("Menu.lnk"),
            desktop_shortcut: home.path().join("Desktop.lnk"),
            registry: HKEY_CURRENT_USER,
        };
        fs::create_dir_all(&place.folder).unwrap();
        let next = place.program().with_extension("new.exe");

        let result = copy(&source, &next, |percent| percent < 50);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);

        let mut last = 0;
        copy(&source, &next, |percent| {
            last = percent;
            true
        })
        .unwrap();
        replace(&next, &place.program()).unwrap();
        assert_eq!(last, 100);
        assert_eq!(fs::read(place.program()).unwrap(), bytes);

        let shortcut = &place.menu_shortcut;
        for is_wanted in [true, false, false] {
            place.place_shortcut(shortcut, is_wanted).unwrap();
            assert_eq!(shortcut.exists(), is_wanted);
        }

        place.register(bytes.len() as u64).unwrap();
        let removal = text_in_registry("UninstallString").unwrap();
        assert_eq!(
            removal,
            format!("\"{}\" --uninstall", place.program().display())
        );
        assert_eq!(text_in_registry("DisplayVersion").unwrap(), VERSION);
        let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(entry()).as_ptr()) };
        check_code(code).unwrap();
        assert!(text_in_registry("UninstallString").is_none());
    }

    #[test]
    fn standard_places_are_shared_by_all_users() {
        let place = Installation::standard().unwrap();
        assert!(place.folder().ends_with(r"Program Files\Screenshotix"));
        assert!(place.menu_shortcut.starts_with(r"C:\ProgramData"));
        assert!(place.desktop_shortcut.starts_with(r"C:\Users\Public"));
    }
}

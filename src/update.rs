use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};

use crate::files;
use crate::launch::Launch;
use crate::recording::messages::{Order, RECORDER_CLASS};
use crate::recording::timeline::Moment;
use crate::texts::Texts;
use crate::win::{self, wide};
use crate::{NAME, agent, pages};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const PUBLIC_KEYS: [&str; 2] = [
    "RWRE2vZMn65PYaf4uRLP93Cs1hM1gpyqWgFPHeHwRNCMtwy45upYiLAl",
    "RWQcaShiW8CeyjWVQ5r86hurwkbK4eS3DGGL5mMrI+b+24X+Mc/FyC/z",
];
const API_SERVER: &str = "api.github.com";
const FILE_SERVER: &str = "github.com";
const NEWEST_RELEASE: &str = "/repos/Twinyao/screenshotix/releases?per_page=1";
const RELEASES: &str = "/Twinyao/screenshotix/releases/download";
const INSTALLER_FILE: &str = "screenshotix-setup.exe";
const TIMEOUT_MS: i32 = 10_000;
const CHUNK_SIZE: usize = 64 * 1024;
const LARGEST_FILE: usize = 64 * 1024 * 1024;
const STATUS_OK: u32 = 200;
const CLOSING_LIMIT: Duration = Duration::from_secs(20);
pub(crate) const PREVIOUS_LIMIT: Duration = Duration::from_secs(1);
const CLOSING_POLL: Duration = Duration::from_millis(100);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

struct Internet(*mut c_void);

impl Internet {
    fn new(handle: *mut c_void) -> io::Result<Self> {
        win::check(!handle.is_null()).map(|()| Self(handle))
    }
}

impl Drop for Internet {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

pub fn find_newer_version() -> io::Result<Option<String>> {
    newer_version(VERSION, &download(API_SERVER, NEWEST_RELEASE, |_| {})?)
}

fn newer_version(current: &str, answer: &[u8]) -> io::Result<Option<String>> {
    let releases: Vec<Release> = serde_json::from_slice(answer)?;
    let Some(release) = releases.first() else {
        return Ok(None);
    };
    let tag = release.tag_name.as_str();
    let newest = tag.strip_prefix('v').unwrap_or_default();
    let is_newer = parse(newest)? > parse(current)?;
    Ok(is_newer.then(|| newest.to_owned()))
}

fn parse(version: &str) -> io::Result<[u32; 3]> {
    let parts: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
    parts
        .and_then(|parts| parts.try_into().ok())
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}

pub fn install(version: &str, on_progress: impl FnMut(usize)) -> io::Result<()> {
    let file = format!("{RELEASES}/v{version}/{INSTALLER_FILE}");
    let texts = Texts::current();
    let (signature, program) = download(FILE_SERVER, &format!("{file}.minisig"), |_| {})
        .and_then(|signature| Ok((signature, download(FILE_SERVER, &file, on_progress)?)))
        .map_err(|_| io::Error::other(texts.update_not_downloaded))?;
    if !is_genuine(&PUBLIC_KEYS, &program, &signature, version) {
        return Err(io::Error::other(texts.update_not_genuine));
    }
    let place = Place::of(env::current_exe()?);
    place.put(&program, probe)?;
    let error = match Launch::Updated.start_from(&place.program) {
        Ok(successor) => wait_for_failure(successor),
        Err(error) => error,
    };
    place.restore()?;
    Err(error)
}

pub fn close_running() {
    let end = Instant::now() + CLOSING_LIMIT;
    agent::send(agent::Request::Quit);
    pages::send(pages::Request::Close);
    Order::Finish(Moment::now()).send();
    while is_anything_open() && Instant::now() < end {
        thread::sleep(CLOSING_POLL);
    }
}

fn is_anything_open() -> bool {
    agent::is_running() || pages::is_open() || win::find_window(RECORDER_CLASS).is_some()
}

pub fn finish() {
    close_running();
    let _ = files::retry(PREVIOUS_LIMIT, remove_previous);
}

pub fn remove_previous() -> io::Result<()> {
    files::remove_if_exists(&Place::of(env::current_exe()?).previous)
}

fn probe(program: &Path) -> io::Result<()> {
    let status = Launch::Probe.start_from(program)?.wait()?;
    if status.success() {
        return Ok(());
    }
    Err(io::Error::other(status.to_string()))
}

fn wait_for_failure(mut successor: Child) -> io::Error {
    match successor.wait() {
        Ok(status) => io::Error::other(status.to_string()),
        Err(error) => error,
    }
}

fn is_genuine(keys: &[&str], program: &[u8], signature: &[u8], version: &str) -> bool {
    let Some(signature) = str::from_utf8(signature)
        .ok()
        .and_then(|text| Signature::decode(text).ok())
    else {
        return false;
    };
    let is_signed = keys
        .iter()
        .filter_map(|key| PublicKey::from_base64(key).ok())
        .any(|key| key.verify(program, &signature, false).is_ok());
    is_signed && signature.trusted_comment() == format!("screenshotix {version}")
}

pub(crate) struct Place {
    program: PathBuf,
    pub(crate) next: PathBuf,
    pub(crate) previous: PathBuf,
}

impl Place {
    pub(crate) fn of(program: PathBuf) -> Self {
        Self {
            next: program.with_extension("new.exe"),
            previous: program.with_extension("old.exe"),
            program,
        }
    }

    fn put(&self, bytes: &[u8], probe: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
        let result = fs::write(&self.next, bytes)
            .and_then(|()| probe(&self.next))
            .and_then(|()| self.swap());
        if result.is_err() {
            let _ = fs::remove_file(&self.next);
        }
        result
    }

    pub(crate) fn swap(&self) -> io::Result<()> {
        if self.program.exists() {
            files::remove_even_running(&self.previous)?;
            fs::rename(&self.program, &self.previous)?;
        }
        fs::rename(&self.next, &self.program)
            .inspect_err(|_| drop(fs::rename(&self.previous, &self.program)))
    }

    fn restore(&self) -> io::Result<()> {
        fs::rename(&self.program, &self.next)?;
        fs::rename(&self.previous, &self.program)?;
        fs::remove_file(&self.next)
    }
}

fn download(server: &str, path: &str, on_progress: impl FnMut(usize)) -> io::Result<Vec<u8>> {
    let program = wide(format!("{NAME}/{VERSION}"));
    let (server, path) = (wide(server), wide(path));
    let session = Internet::new(unsafe {
        WinHttpOpen(
            program.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        )
    })?;
    let is_limited =
        unsafe { WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS) };
    win::check(is_limited != 0)?;
    let connection = Internet::new(unsafe {
        WinHttpConnect(session.0, server.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0)
    })?;
    let request = Internet::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            null(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;
    win::check(unsafe { WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) } != 0)?;
    win::check(unsafe { WinHttpReceiveResponse(request.0, null_mut()) } != 0)?;
    if number(&request, WINHTTP_QUERY_STATUS_CODE)? != STATUS_OK {
        return Err(io::ErrorKind::NotFound.into());
    }
    read(&request, on_progress)
}

fn number(request: &Internet, header: u32) -> io::Result<u32> {
    let mut value = 0_u32;
    let mut size = size_of::<u32>() as u32;
    let is_read = unsafe {
        WinHttpQueryHeaders(
            request.0,
            header | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut value).cast(),
            &raw mut size,
            null_mut(),
        )
    };
    win::check(is_read != 0).map(|()| value)
}

fn read(request: &Internet, mut on_progress: impl FnMut(usize)) -> io::Result<Vec<u8>> {
    let whole = number(request, WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as usize;
    let mut answer = Vec::new();
    let mut chunk = vec![0; CHUNK_SIZE];
    loop {
        let mut length = 0;
        let place = chunk.as_mut_ptr().cast();
        let is_read =
            unsafe { WinHttpReadData(request.0, place, CHUNK_SIZE as u32, &raw mut length) };
        win::check(is_read != 0)?;
        if length == 0 {
            return Ok(answer);
        }
        answer.extend_from_slice(&chunk[..length as usize]);
        if answer.len() > LARGEST_FILE {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        on_progress((answer.len() * 100).checked_div(whole).unwrap_or(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "RWS9eOu1AS4QsM3nfVZ1xqE3+i5knzNXFt0k5fdS/Qy9B99DVmLEsf7U";
    const SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RUS9eOu1AS4QsF3kZAqC/B5D8kiO2RAaGgRqstl0uLgN2EPhaCjva6j3a2Ebt3tVTHPz8Spw945oDAdgOFYY6oH1SYK1tlsDtQY=
trusted comment: screenshotix 0.2.0
JKg6/QamIqNt0d5wQgdkey9G0u4bRe6wnXEn/YR/Z4dmhWmaPekkc716EbOHoJXwnx566iy1Q+qFlReGlVcQCA==
";
    const FOREIGN_SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RUQ8ab5p3EDzBztVbsnpXVq30p8fx5eCBAFSiGbeJRj6y5It++G0c1kLm065BtePQ57u3a9ap8cAK6W/5V4J7kaN/hhjVBgaUw8=
trusted comment: screenshotix 0.2.0
J3dkKlCxwsruhE1ZevnpuZqMfZ9HRMs+JlPEKYS8dIYlG+pPCdlssebhLc4WWFB3JjpokPIHdTMy/zjpwcbhBQ==
";

    #[test]
    fn only_the_signed_program_of_the_offered_version_is_genuine() {
        let edited = SIGNATURE.replace("0.2.0", "0.3.0");
        for (keys, program, signature, version, expected) in [
            (&[KEY][..], "program", SIGNATURE, "0.2.0", true),
            (&[KEY], "Program", SIGNATURE, "0.2.0", false),
            (&[KEY], "program", SIGNATURE, "0.3.0", false),
            (&[KEY], "program", &edited, "0.3.0", false),
            (&[KEY], "program", FOREIGN_SIGNATURE, "0.2.0", false),
            (&[KEY], "program", "", "0.2.0", false),
            (&[], "program", SIGNATURE, "0.2.0", false),
        ] {
            let result = is_genuine(keys, program.as_bytes(), signature.as_bytes(), version);
            assert_eq!(result, expected, "{program} {version} {signature}");
        }
    }

    #[test]
    fn built_in_keys_are_readable() {
        for key in PUBLIC_KEYS {
            assert!(PublicKey::from_base64(key).is_ok(), "{key}");
        }
    }

    fn place(folder: &Path) -> Place {
        let place = Place::of(folder.join("Screenshotix.exe"));
        fs::write(&place.program, "old").unwrap();
        place
    }

    #[test]
    fn new_program_takes_the_place_of_the_old_one_and_can_give_it_back() {
        let folder = tempfile::tempdir().unwrap();
        let place = place(folder.path());
        place.put(b"new", |_| Ok(())).unwrap();
        assert_eq!(fs::read(&place.program).unwrap(), b"new");
        assert_eq!(fs::read(&place.previous).unwrap(), b"old");
        place.restore().unwrap();
        assert_eq!(fs::read(&place.program).unwrap(), b"old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn first_program_comes_to_an_empty_folder() {
        let folder = tempfile::tempdir().unwrap();
        let place = Place::of(folder.path().join("Screenshotix.exe"));
        fs::write(&place.next, "new").unwrap();
        place.swap().unwrap();
        assert_eq!(fs::read(&place.program).unwrap(), b"new");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn program_that_does_not_start_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let place = place(folder.path());
        let refuse = |_: &Path| Err(io::ErrorKind::PermissionDenied.into());
        assert!(place.put(b"new", refuse).is_err());
        assert_eq!(fs::read(&place.program).unwrap(), b"old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    fn newer(current: &str, tag: &str) -> io::Result<Option<String>> {
        let answer = format!(r#"[{{"tag_name":"{tag}","draft":false}}]"#);
        newer_version(current, answer.as_bytes())
    }

    #[test]
    fn offers_only_a_newer_version() {
        for (current, tag, expected) in [
            ("0.1.1", "v0.1.2", Some("0.1.2")),
            ("0.1.9", "v0.1.10", Some("0.1.10")),
            ("0.9.9", "v1.0.0", Some("1.0.0")),
            ("0.1.1", "v0.1.1", None),
            ("0.1.1", "v0.1.0", None),
        ] {
            assert_eq!(newer(current, tag).unwrap().as_deref(), expected, "{tag}");
        }
        assert_eq!(newer_version(VERSION, b"[]").unwrap(), None);
    }

    #[test]
    fn rejects_an_answer_without_a_version() {
        for tag in [
            "",
            "v",
            "latest",
            "1.0.0",
            "v1.2",
            "v1.2.3.4",
            "v1.2.3-beta",
        ] {
            assert!(newer("0.1.1", tag).is_err(), "{tag}");
        }
        assert!(newer_version(VERSION, br#"{"message":"rate limit"}"#).is_err());
    }
}

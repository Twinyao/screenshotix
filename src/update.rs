use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};

use serde::Deserialize;
use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};

use crate::NAME;
use crate::win::{self, wide};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DOWNLOAD_PAGE: &str = "https://github.com/Twinyao/screenshotix/releases/latest";
const SERVER: &str = "api.github.com";
const NEWEST_RELEASE: &str = "/repos/Twinyao/screenshotix/releases?per_page=1";
const TIMEOUT_MS: i32 = 10_000;
const CHUNK_SIZE: usize = 8 * 1024;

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
    newer_version(VERSION, &download(NEWEST_RELEASE)?)
}

fn newer_version(current: &str, answer: &[u8]) -> io::Result<Option<String>> {
    let releases: Vec<Release> = serde_json::from_slice(answer)?;
    let Some(release) = releases.first() else {
        return Ok(None);
    };
    let tag = release.tag_name.as_str();
    let newest = tag.strip_prefix('v').unwrap_or(tag);
    let is_newer = parse(newest)? > parse(current)?;
    Ok(is_newer.then(|| newest.to_owned()))
}

fn parse(version: &str) -> io::Result<[u32; 3]> {
    let parts: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
    parts
        .and_then(|parts| parts.try_into().ok())
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn download(path: &str) -> io::Result<Vec<u8>> {
    let program = wide(format!("{NAME}/{VERSION}"));
    let (server, path) = (wide(SERVER), wide(path));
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
    read(&request)
}

fn read(request: &Internet) -> io::Result<Vec<u8>> {
    let mut answer = Vec::new();
    let mut chunk = [0; CHUNK_SIZE];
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn newer(current: &str, tag: &str) -> io::Result<Option<String>> {
        let answer = format!(r#"[{{"tag_name":"{tag}","draft":false}}]"#);
        newer_version(current, answer.as_bytes())
    }

    #[test]
    fn offers_only_a_newer_version() {
        for (current, tag, expected) in [
            ("0.1.1", "v0.1.2", Some("0.1.2")),
            ("0.1.9", "v0.1.10", Some("0.1.10")),
            ("0.9.9", "1.0.0", Some("1.0.0")),
            ("0.1.1", "v0.1.1", None),
            ("0.1.1", "v0.1.0", None),
        ] {
            assert_eq!(newer(current, tag).unwrap().as_deref(), expected, "{tag}");
        }
        assert_eq!(newer_version(VERSION, b"[]").unwrap(), None);
    }

    #[test]
    fn rejects_an_answer_without_a_version() {
        for tag in ["", "v", "latest", "v1.2", "v1.2.3.4", "v1.2.3-beta"] {
            assert!(newer("0.1.1", tag).is_err(), "{tag}");
        }
        assert!(newer_version(VERSION, br#"{"message":"rate limit"}"#).is_err());
    }
}

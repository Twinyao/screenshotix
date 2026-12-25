use std::path::Path;
use std::ptr::null;
use std::time::{Duration, Instant};
use std::{env, fs, io, process, thread};

use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};

use crate::win::wide;

const RETRY_POLL: Duration = Duration::from_millis(100);

pub fn replace(
    file: &Path,
    bytes: &[u8],
    discard: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut draft = file.as_os_str().to_owned();
    draft.push(format!(".{}.part", process::id()));
    let result = fs::write(&draft, bytes)
        .and_then(|()| if file.exists() { discard(file) } else { Ok(()) })
        .and_then(|()| fs::rename(&draft, file));
    if result.is_err() {
        let _ = fs::remove_file(&draft);
    }
    result
}

pub fn remove_if_exists(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub fn remove_even_running(program: &Path) -> io::Result<()> {
    if remove_if_exists(program).is_ok() {
        return Ok(());
    }
    let moved = env::temp_dir().join(format!("screenshotix-{}-old.exe", process::id()));
    fs::rename(program, &moved)?;
    remove_at_restart(&moved);
    Ok(())
}

pub fn remove_at_restart(file: &Path) {
    unsafe { MoveFileExW(wide(file).as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
}

pub fn retry(limit: Duration, mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let end = Instant::now() + limit;
    loop {
        let result = action();
        if result.is_ok() || Instant::now() > end {
            return result;
        }
        thread::sleep(RETRY_POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_file_takes_the_place_of_the_old_one() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("shot.png");
        fs::write(&file, "old").unwrap();
        let kept = folder.path().join("bin");
        replace(&file, b"new", |old| fs::rename(old, &kept)).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"new");
        assert_eq!(fs::read(&kept).unwrap(), b"old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
    }

    #[test]
    fn nothing_extra_stays_when_the_old_file_cannot_be_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("shot.png");
        fs::write(&file, "old").unwrap();
        let refuse = |_: &Path| Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert!(replace(&file, b"new", refuse).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn busy_file_is_tried_until_it_is_free_or_the_time_is_over() {
        let mut attempts = 0;
        let result = retry(Duration::from_secs(5), || {
            attempts += 1;
            free_after_two(attempts)
        });
        assert!(result.is_ok());
        assert_eq!(attempts, 2);
        assert!(retry(Duration::ZERO, || free_after_two(0)).is_err());
    }

    fn free_after_two(attempts: usize) -> io::Result<()> {
        if attempts > 1 {
            return Ok(());
        }
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

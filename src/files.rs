use std::path::Path;
use std::{fs, io, process};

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
}

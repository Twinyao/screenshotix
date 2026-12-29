use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_NOT_SAME_DEVICE, ERROR_SHARING_VIOLATION, MAX_PATH,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_DELETE_ON_CLOSE,
    FILE_SHARE_READ, GetDiskFreeSpaceExW, GetFileInformationByHandle, MoveFileExW,
};

use crate::win::{check, wide};
use crate::{NAME, files};

pub const EXTENSION: &str = "mp4";
const LOCK_EXTENSION: &str = "lock";
const COPY_EXTENSION: &str = "part";
const NOTE_EXTENSION: &str = "copy";
const LONGEST_NAME_AND_FOLDER: usize = MAX_PATH as usize - " (999).part\0".len();
const NOT_SHARED: u32 = 0;
const LOCKED: i32 = ERROR_SHARING_VIOLATION as i32;
const REFUSED: i32 = ERROR_ACCESS_DENIED as i32;
const OTHER_DRIVE: i32 = ERROR_NOT_SAME_DEVICE as i32;
const BUSY_LIMIT: Duration = Duration::from_secs(3);
const PORTION: usize = 4 * 1024 * 1024;

pub fn folder() -> io::Result<PathBuf> {
    let data = dirs::data_local_dir().ok_or(io::ErrorKind::NotFound)?;
    Ok(data.join(NAME).join("recordings"))
}

pub fn orphans(folder: &Path) -> Vec<PathBuf> {
    abandoned(folder).filter(|file| has_content(file)).collect()
}

pub fn remove_empty(folder: &Path) {
    for file in abandoned(folder).filter(|file| is_empty(file)) {
        let _ = Draft::claim(&file).and_then(Draft::discard);
    }
}

fn abandoned(folder: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|file| file.extension().is_some_and(|kind| kind == EXTENSION))
        .filter(|file| is_abandoned(file))
}

fn has_content(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|details| details.len() > 0)
}

fn is_empty(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|details| details.len() == 0)
}

pub fn free_space(folder: &Path) -> io::Result<u64> {
    let mut free = 0;
    check(
        unsafe {
            GetDiskFreeSpaceExW(
                wide(existing(folder)).as_ptr(),
                &raw mut free,
                null_mut(),
                null_mut(),
            )
        } != 0,
    )?;
    Ok(free)
}

pub fn drive_of(folder: &Path) -> io::Result<u32> {
    let folder = OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(existing(folder))?;
    let mut details = BY_HANDLE_FILE_INFORMATION::default();
    check(unsafe { GetFileInformationByHandle(folder.as_raw_handle(), &raw mut details) } != 0)?;
    Ok(details.dwVolumeSerialNumber)
}

fn existing(folder: &Path) -> &Path {
    let mut folders = folder.ancestors();
    folders.find(|folder| folder.is_dir()).unwrap_or(folder)
}

pub struct Draft {
    file: PathBuf,
    _lock: File,
}

pub struct Saved {
    pub file: PathBuf,
    pub leftover: Option<Draft>,
}

impl Draft {
    pub fn create(folder: &Path, name: &str) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let mut created = None;
        let file = place(folder, name, EXTENSION, |file| {
            let lock = lock(file).map_err(|error| match error.raw_os_error() {
                Some(LOCKED) => io::ErrorKind::AlreadyExists.into(),
                _ => error,
            })?;
            File::create_new(file)?;
            created = Some(lock);
            Ok(())
        })?;
        let lock = created.ok_or(io::ErrorKind::NotFound)?;
        Ok(Self { file, _lock: lock })
    }

    pub fn claim(file: &Path) -> io::Result<Self> {
        let lock = lock(file)?;
        fs::metadata(file)?;
        remove_unfinished_copy(file);
        Ok(Self {
            file: file.to_owned(),
            _lock: lock,
        })
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn name(&self) -> String {
        name_of(&self.file)
    }

    pub fn open(&self) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ)
            .open(&self.file)
    }

    pub fn move_to(
        self,
        folder: &Path,
        extension: &str,
        on_progress: impl FnMut(),
    ) -> io::Result<Saved> {
        fs::create_dir_all(folder)?;
        let name = self.name();
        let moved = place(folder, &name, extension, |target| {
            rename(&self.file, target)
        });
        match moved {
            Err(error) if error.raw_os_error() == Some(OTHER_DRIVE) => {
                self.copy_to(folder, extension, on_progress)
            }
            result => result.map(|file| Saved {
                file,
                leftover: None,
            }),
        }
    }

    fn copy_to(
        self,
        folder: &Path,
        extension: &str,
        on_progress: impl FnMut(),
    ) -> io::Result<Saved> {
        let name = self.name();
        let copy = place(folder, &name, COPY_EXTENSION, |target| {
            File::create_new(target).map(drop)
        })?;
        let note = self.file.with_extension(NOTE_EXTENSION);
        let _ = fs::write(&note, copy.to_string_lossy().as_bytes());
        let copied = fill(&copy, &self.file, on_progress)
            .and_then(|()| place(folder, &name, extension, |target| rename(&copy, target)));
        if copied.is_ok() || remove(&copy).is_ok() {
            let _ = remove(&note);
        }
        let file = copied?;
        let leftover = remove(&self.file).is_err().then_some(self);
        Ok(Saved { file, leftover })
    }

    pub fn discard(self) -> io::Result<()> {
        remove(&self.file)
    }
}

fn name_of(file: &Path) -> String {
    file.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn place(
    folder: &Path,
    name: &str,
    extension: &str,
    mut action: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let name = shortened(
        name,
        LONGEST_NAME_AND_FOLDER.saturating_sub(wide(folder).len()),
    );
    let mut number = 1_u32;
    loop {
        let suffix = if number == 1 {
            String::new()
        } else {
            format!(" ({number})")
        };
        let file = folder.join(format!("{name}{suffix}.{extension}"));
        match action(&file) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            result => return result.map(|()| file),
        }
    }
}

fn shortened(name: &str, room: usize) -> &str {
    let mut length = 0;
    let end = name.char_indices().find(|(_, symbol)| {
        length += symbol.len_utf16();
        length > room
    });
    end.map_or(name, |(end, _)| name[..end].trim_end())
}

fn lock(file: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(NOT_SHARED)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(file.with_extension(LOCK_EXTENSION))
}

fn is_abandoned(file: &Path) -> bool {
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(NOT_SHARED)
        .open(file.with_extension(LOCK_EXTENSION));
    match lock {
        Ok(_) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    when_free(|| check(unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } != 0))
}

fn remove(file: &Path) -> io::Result<()> {
    when_free(|| files::remove_if_exists(file))
}

fn fill(copy: &Path, source: &Path, mut on_progress: impl FnMut()) -> io::Result<()> {
    let mut source = when_free(|| File::open(source))?;
    let mut copy = when_free(|| OpenOptions::new().write(true).open(copy))?;
    let mut portion = vec![0; PORTION];
    loop {
        let length = source.read(&mut portion)?;
        if length == 0 {
            return copy.sync_all();
        }
        copy.write_all(&portion[..length])?;
        copy.sync_data()?;
        on_progress();
    }
}

fn remove_unfinished_copy(draft: &Path) {
    let note = draft.with_extension(NOTE_EXTENSION);
    if let Ok(copy) = fs::read_to_string(&note)
        && files::remove_if_exists(Path::new(&copy)).is_ok()
    {
        let _ = remove(&note);
    }
}

fn when_free<T>(mut action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut finished = None;
    files::retry(BUSY_LIMIT, || match action() {
        Err(error) if is_busy(&error) => Err(error),
        result => {
            finished = Some(result);
            Ok(())
        }
    })?;
    finished.unwrap_or(Err(io::ErrorKind::ResourceBusy.into()))
}

fn is_busy(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(LOCKED | REFUSED))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::thread::{self, JoinHandle};
    use std::time::Instant;

    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_DISK_FULL};
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_WRITE;

    use super::*;

    fn drafts() -> (tempfile::TempDir, PathBuf) {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("recordings");
        (place, folder)
    }

    fn write(draft: &Draft, text: &str) {
        draft.open().unwrap().write_all(text.as_bytes()).unwrap();
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn reader(file: &Path) -> File {
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(file)
            .unwrap()
    }

    fn hold_for_a_moment(file: &Path) -> JoinHandle<()> {
        let reader = reader(file);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            drop(reader);
        })
    }

    #[test]
    fn draft_moves_beside_files_of_the_same_name() {
        let (place, folder) = drafts();
        let target = place.path().join("Videos");
        for (text, expected) in [("one", "Clip.mp4"), ("two", "Clip (2).mp4")] {
            let draft = Draft::create(&folder, "Clip").unwrap();
            write(&draft, text);
            assert_eq!(names(&folder), ["Clip.lock", "Clip.mp4"]);
            let file = draft.move_to(&target, "mp4", || {}).unwrap().file;
            assert_eq!(file, target.join(expected));
            assert_eq!(fs::read_to_string(file).unwrap(), text);
            assert!(names(&folder).is_empty());
        }
        let draft = Draft::create(&folder, "Clip").unwrap();
        assert_eq!(
            draft.move_to(&target, "m4a", || {}).unwrap().file,
            target.join("Clip.m4a")
        );
        assert_eq!(fs::read_to_string(target.join("Clip.mp4")).unwrap(), "one");
    }

    #[test]
    fn draft_goes_to_another_drive_as_a_copy() {
        let (place, folder) = drafts();
        let target = place.path().join("Videos");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("Clip.mp4"), "old").unwrap();
        fs::write(target.join("Clip.part"), "foreign").unwrap();
        let draft = Draft::create(&folder, "Clip").unwrap();
        write(&draft, "new");
        let Saved { file, leftover } = draft.copy_to(&target, "mp4", || {}).unwrap();
        assert!(leftover.is_none());
        assert_eq!(file, target.join("Clip (2).mp4"));
        assert_eq!(fs::read_to_string(file).unwrap(), "new");
        assert_eq!(names(&target), ["Clip (2).mp4", "Clip.mp4", "Clip.part"]);
        assert!(names(&folder).is_empty());
    }

    #[test]
    fn failed_move_keeps_the_draft_as_an_orphan() {
        let (place, folder) = drafts();
        let target = place.path().join("file instead of a folder");
        fs::write(&target, "").unwrap();
        let draft = Draft::create(&folder, "Clip").unwrap();
        write(&draft, "text");
        assert!(draft.move_to(&target, "mp4", || {}).is_err());
        assert_eq!(orphans(&folder), [folder.join("Clip.mp4")]);
        let draft = Draft::claim(&folder.join("Clip.mp4")).unwrap();
        assert!(draft.copy_to(&target, "mp4", || {}).is_err());
        assert_eq!(names(&folder), ["Clip.mp4"]);
        assert_eq!(names(place.path()).len(), 2);
    }

    #[test]
    fn copy_is_noted_while_it_grows_and_goes_when_it_fails() {
        let (place, folder) = drafts();
        let target = place.path().join("Videos");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("Clip.part"), "foreign").unwrap();
        let draft = Draft::create(&folder, "Clip").unwrap();
        write(&draft, "text");
        let closed = OpenOptions::new()
            .write(true)
            .share_mode(NOT_SHARED)
            .open(&draft.file)
            .unwrap();
        let place = target.clone();
        let copying = thread::spawn(move || draft.copy_to(&place, "mp4", || {}).is_err());
        let copy = target.join("Clip (2).part");
        while fs::read_to_string(folder.join("Clip.copy")).ok().as_deref() != copy.to_str() {
            assert!(!copying.is_finished());
            thread::yield_now();
        }
        assert!(copy.exists());
        assert!(copying.join().unwrap());
        drop(closed);
        assert_eq!(names(&target), ["Clip.part"]);
        assert_eq!(names(&folder), ["Clip.mp4"]);
    }

    #[test]
    fn draft_held_for_a_moment_is_saved_and_not_offered_again() {
        let ways: [fn(Draft, &Path) -> io::Result<Saved>; 2] = [
            |draft, target| draft.move_to(target, "mp4", || {}),
            |draft, target| draft.copy_to(target, "mp4", || {}),
        ];
        for save in ways {
            let (place, folder) = drafts();
            let target = place.path().join("Videos");
            fs::create_dir(&target).unwrap();
            let draft = Draft::create(&folder, "Clip").unwrap();
            write(&draft, "text");
            let holder = hold_for_a_moment(&draft.file);
            let Saved { file, leftover } = save(draft, &target).unwrap();
            holder.join().unwrap();
            assert!(leftover.is_none());
            assert_eq!(fs::read_to_string(file).unwrap(), "text");
            assert_eq!(names(&target), ["Clip.mp4"]);
            assert!(names(&folder).is_empty());
        }
    }

    #[test]
    fn copied_draft_that_cannot_be_removed_is_given_back() {
        let (place, folder) = drafts();
        let target = place.path().join("Videos");
        fs::create_dir(&target).unwrap();
        let draft = Draft::create(&folder, "Clip").unwrap();
        write(&draft, "text");
        let reader = reader(&draft.file);
        let Saved { file, leftover } = draft.copy_to(&target, "mp4", || {}).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "text");
        assert!(orphans(&folder).is_empty());
        drop(reader);
        leftover.unwrap().discard().unwrap();
        assert!(names(&folder).is_empty());
    }

    #[test]
    fn only_a_busy_file_is_waited_for() {
        let start = Instant::now();
        for code in [ERROR_NOT_SAME_DEVICE, ERROR_ALREADY_EXISTS, ERROR_DISK_FULL] {
            let refuse = || Err::<(), _>(io::Error::from_raw_os_error(code as i32));
            let error = when_free(refuse).unwrap_err();
            assert_eq!(error.raw_os_error(), Some(code as i32));
        }
        assert!(start.elapsed() < BUSY_LIMIT);
    }

    #[test]
    fn copy_interrupted_by_a_crash_goes_when_the_draft_is_claimed() {
        let (place, folder) = drafts();
        fs::create_dir(&folder).unwrap();
        let copy = place.path().join("Clip.part");
        fs::write(&copy, "te").unwrap();
        fs::write(folder.join("Clip.mp4"), "text").unwrap();
        fs::write(folder.join("Clip.copy"), copy.to_str().unwrap()).unwrap();
        assert_eq!(orphans(&folder), [folder.join("Clip.mp4")]);
        let draft = Draft::claim(&folder.join("Clip.mp4")).unwrap();
        assert!(!copy.exists());
        assert_eq!(names(&folder), ["Clip.lock", "Clip.mp4"]);
        draft.discard().unwrap();
    }

    #[test]
    fn note_held_for_a_moment_goes_after_a_copy_and_a_claim() {
        let (place, folder) = drafts();
        let target = place.path().join("Videos");
        fs::create_dir(&target).unwrap();
        let note = folder.join("Clip.copy");
        let draft = Draft::create(&folder, "Clip").unwrap();
        fs::write(&note, "").unwrap();
        let holder = hold_for_a_moment(&note);
        draft.copy_to(&target, "mp4", || {}).unwrap();
        holder.join().unwrap();
        assert!(names(&folder).is_empty());
        fs::write(folder.join("Clip.mp4"), "text").unwrap();
        fs::write(&note, target.join("Clip.part").to_str().unwrap()).unwrap();
        let holder = hold_for_a_moment(&note);
        let draft = Draft::claim(&folder.join("Clip.mp4")).unwrap();
        holder.join().unwrap();
        assert_eq!(names(&folder), ["Clip.lock", "Clip.mp4"]);
        draft.discard().unwrap();
    }

    #[test]
    fn empty_drafts_are_removed_unless_they_are_in_use() {
        let (_place, folder) = drafts();
        let recording = Draft::create(&folder, "Now").unwrap();
        for (name, text) in [("Empty.mp4", ""), ("Full.mp4", "text"), ("notes.txt", "")] {
            fs::write(folder.join(name), text).unwrap();
        }
        remove_empty(&folder);
        drop(recording);
        assert_eq!(names(&folder), ["Full.mp4", "Now.mp4", "notes.txt"]);
    }

    #[test]
    fn busy_draft_is_not_moved_and_not_lost() {
        let (place, folder) = drafts();
        let target = place.path().join("Videos");
        let draft = Draft::create(&folder, "Clip").unwrap();
        write(&draft, "text");
        let busy = draft.open().unwrap();
        assert!(draft.move_to(&target, "mp4", || {}).is_err());
        drop(busy);
        assert!(names(&target).is_empty());
        assert_eq!(orphans(&folder).len(), 1);
    }

    #[test]
    fn only_abandoned_drafts_are_offered() {
        let (_place, folder) = drafts();
        assert!(orphans(&folder).is_empty());
        let recording = Draft::create(&folder, "Now").unwrap();
        write(&recording, "text");
        fs::write(folder.join("Crashed 1.2.mp4"), "text").unwrap();
        fs::write(folder.join("Power.mp4"), "text").unwrap();
        fs::write(folder.join("Power.lock"), "").unwrap();
        fs::write(folder.join("Empty.mp4"), "").unwrap();
        fs::write(folder.join("notes.txt"), "text").unwrap();
        let expected = ["Crashed 1.2.mp4", "Power.mp4"].map(|name| folder.join(name));
        assert_eq!(orphans(&folder), expected);
        assert!(Draft::claim(&folder.join("Now.mp4")).is_err());
        assert!(Draft::claim(&folder.join("Missing.mp4")).is_err());
        let claimed = Draft::claim(&expected[1]).unwrap();
        assert_eq!(orphans(&folder), expected[..1]);
        claimed.discard().unwrap();
        drop(recording);
        assert_eq!(
            names(&folder),
            ["Crashed 1.2.mp4", "Empty.mp4", "Now.mp4", "notes.txt"]
        );
    }

    #[test]
    fn file_that_has_just_gone_has_no_content_and_is_not_empty() {
        let (place, _) = drafts();
        let gone = place.path().join("Gone.mp4");
        assert!(!has_content(&gone));
        assert!(!is_empty(&gone));
    }

    #[test]
    fn draft_is_created_while_another_of_its_name_goes() {
        let (_place, folder) = drafts();
        for _ in 0..100 {
            let old = Draft::create(&folder, "Clip").unwrap();
            let going = thread::spawn(move || old.discard().unwrap());
            let new = Draft::create(&folder, "Clip").unwrap();
            going.join().unwrap();
            new.discard().unwrap();
        }
        assert!(names(&folder).is_empty());
    }

    #[test]
    fn repeated_names_do_not_meet() {
        let (_place, folder) = drafts();
        let first = Draft::create(&folder, "Clip 1.5").unwrap();
        let second = Draft::create(&folder, "Clip 1.5").unwrap();
        assert_eq!(first.name(), "Clip 1.5");
        assert_eq!(second.name(), "Clip 1.5 (2)");
        assert_eq!(second.file, folder.join("Clip 1.5 (2).mp4"));
    }

    #[test]
    fn long_copy_tells_its_progress() {
        let (place, folder) = drafts();
        let target = place.path().join("Videos");
        fs::create_dir(&target).unwrap();
        let draft = Draft::create(&folder, "Clip").unwrap();
        let length = PORTION as u64 + 1;
        draft.open().unwrap().set_len(length).unwrap();
        let mut steps = 0;
        let saved = draft.copy_to(&target, "mp4", || steps += 1).unwrap();
        assert_eq!(fs::metadata(saved.file).unwrap().len(), length);
        assert_eq!(steps, 2);
    }

    #[test]
    fn open_draft_is_readable_but_cannot_be_deleted() {
        let (_place, folder) = drafts();
        let draft = Draft::create(&folder, "Clip").unwrap();
        let mut file = draft.open().unwrap();
        file.write_all(b"text").unwrap();
        let mut text = String::new();
        reader(&draft.file).read_to_string(&mut text).unwrap();
        assert_eq!(text, "text");
        assert!(fs::remove_file(&draft.file).is_err());
        assert!(fs::remove_file(folder.join("Clip.lock")).is_err());
    }

    #[test]
    fn name_is_shortened_to_the_longest_path() {
        let (place, folder) = drafts();
        let target = place.path().join("f".repeat(120));
        for _ in 0..2 {
            let draft = Draft::create(&folder, &"\u{1F600}".repeat(110)).unwrap();
            let file = draft.move_to(&target, "mp4", || {}).unwrap().file;
            assert!(wide(&file).len() <= MAX_PATH as usize);
        }
        assert_eq!(names(&target).len(), 2);
    }

    #[test]
    fn free_space_is_known_before_the_folder_exists() {
        let (place, folder) = drafts();
        let free = free_space(&folder.join("deep")).unwrap();
        assert!(free > 0);
        assert!(!folder.exists());
        assert!(free.abs_diff(free_space(place.path()).unwrap()) < free);
    }
}

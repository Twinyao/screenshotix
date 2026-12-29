use std::sync::Arc;

use windows::Win32::Media::MediaFoundation::{MFLockSharedWorkQueue, MFUnlockWorkQueue};
use windows_core::PCWSTR;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};

use crate::win::wide;

const CAPTURE_TASK: &str = "Capture";

pub struct Priority(HANDLE);

impl Priority {
    pub fn for_capture() -> Self {
        let mut index = 0;
        let task = wide(CAPTURE_TASK);
        Self(unsafe { AvSetMmThreadCharacteristicsW(task.as_ptr(), &raw mut index) })
    }
}

impl Drop for Priority {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { AvRevertMmThreadCharacteristics(self.0) };
        }
    }
}

pub struct WorkQueue(u32);

impl WorkQueue {
    pub fn for_capture() -> Option<Arc<Self>> {
        let (mut index, mut queue) = (0, 0);
        let task = wide(CAPTURE_TASK);
        let name = PCWSTR(task.as_ptr());
        unsafe { MFLockSharedWorkQueue(name, 0, &raw mut index, &raw mut queue) }.ok()?;
        Some(Arc::new(Self(queue)))
    }

    pub const fn number(&self) -> u32 {
        self.0
    }
}

impl Drop for WorkQueue {
    fn drop(&mut self) {
        let _ = unsafe { MFUnlockWorkQueue(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};

    use super::*;
    use crate::recording::media;

    #[test]
    fn capture_goes_before_other_work_until_it_ends() {
        if !media::is_available() {
            return;
        }
        let current = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let usual = current();
        let priority = Priority::for_capture();
        assert!(current() > usual);
        drop(priority);
        assert_eq!(current(), usual);
    }
}

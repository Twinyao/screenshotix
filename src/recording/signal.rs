use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null;

use windows_core::{Error, Result};
use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, INFINITE,
    SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects,
};

pub struct Signal(OwnedHandle);

impl Signal {
    pub fn lasting() -> Result<Self> {
        Self::new(true)
    }

    pub fn passing() -> Result<Self> {
        Self::new(false)
    }

    fn new(is_lasting: bool) -> Result<Self> {
        owned(unsafe { CreateEventW(null(), is_lasting.into(), 0, null()) }).map(Self)
    }

    pub fn set(&self) {
        unsafe { SetEvent(self.handle()) };
    }

    pub fn handle(&self) -> HANDLE {
        self.0.as_raw_handle()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    InTime,
    BySignal,
}

pub struct Alarm(OwnedHandle);

impl Alarm {
    pub fn new() -> Result<Self> {
        let timer = unsafe {
            CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        owned(timer).map(Self)
    }

    pub fn wait(&self, time: i64, signal: &Signal) -> Wake {
        let handles = [signal.handle(), self.0.as_raw_handle()];
        let due = -time;
        let event = unsafe {
            SetWaitableTimer(handles[1], &raw const due, 0, None, null(), 0);
            WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE)
        };
        match event {
            WAIT_OBJECT_0 => Wake::BySignal,
            _ => Wake::InTime,
        }
    }
}

fn owned(handle: HANDLE) -> Result<OwnedHandle> {
    if handle.is_null() {
        return Err(Error::from_thread());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::recording::timeline::SECOND;

    #[test]
    fn alarm_waits_its_time_and_ends_at_once_at_a_signal() {
        let alarm = Alarm::new().unwrap();
        let stop = Signal::lasting().unwrap();
        let start = Instant::now();
        assert_eq!(alarm.wait(SECOND / 50, &stop), Wake::InTime);
        assert!(start.elapsed() >= Duration::from_millis(19));
        stop.set();
        for _ in 0..2 {
            assert_eq!(alarm.wait(100 * SECOND, &stop), Wake::BySignal);
        }
        assert!(start.elapsed() < Duration::from_secs(50));
    }
}

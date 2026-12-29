use std::mem;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Power::{
    PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired,
    PowerSetRequest,
};
use windows_sys::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, POWER_REQUEST_CONTEXT_SIMPLE_STRING,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, REASON_CONTEXT, REASON_CONTEXT_0, SetProcessInformation,
};
use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

use crate::recording::timeline::{Moment, SECOND};
use crate::texts::Texts;
use crate::win::wide;

const SHORTEST_SLEEP: i64 = SECOND;

pub fn forbid_slowing_down() {
    let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    let timers = PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
    let _ = forbid(speed | timers) || forbid(speed);
}

fn forbid(kinds: u32) -> bool {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: kinds,
        StateMask: 0,
    };
    let size = size_of_val(&state) as u32;
    let place = (&raw const state).cast();
    unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, place, size) != 0 }
}

pub struct Awake {
    request: OwnedHandle,
    is_display_held: bool,
}

impl Awake {
    pub fn new() -> Option<Self> {
        let mut reason = wide(Texts::current().recording.in_progress);
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: reason.as_mut_ptr(),
            },
        };
        let request = unsafe { PowerCreateRequest(&raw const context) };
        if request == INVALID_HANDLE_VALUE || request.is_null() {
            return None;
        }
        unsafe { PowerSetRequest(request, PowerRequestSystemRequired) };
        Some(Self {
            request: unsafe { OwnedHandle::from_raw_handle(request) },
            is_display_held: false,
        })
    }

    #[cfg(test)]
    pub const fn holds_display(&self) -> bool {
        self.is_display_held
    }

    pub fn hold_display(&mut self, is_wanted: bool) {
        if mem::replace(&mut self.is_display_held, is_wanted) == is_wanted {
            return;
        }
        let change = if is_wanted {
            PowerSetRequest
        } else {
            PowerClearRequest
        };
        unsafe { change(self.request.as_raw_handle(), PowerRequestDisplayRequired) };
    }
}

pub struct SleepWatch {
    seen: Moment,
    awake: i64,
}

impl SleepWatch {
    pub fn start(now: Moment) -> Self {
        Self {
            seen: now,
            awake: time_awake(),
        }
    }

    #[cfg(test)]
    pub fn after_an_hour_asleep(now: Moment) -> Self {
        Self {
            seen: now,
            awake: time_awake() + 3_600 * SECOND,
        }
    }

    pub fn start_of_sleep(&mut self, now: Moment) -> Option<Moment> {
        self.start_of_sleep_with(now, time_awake())
    }

    fn start_of_sleep_with(&mut self, now: Moment, awake: i64) -> Option<Moment> {
        let slept = (now.0 - self.seen.0) - (awake - self.awake);
        let last = mem::replace(self, Self { seen: now, awake });
        (slept >= SHORTEST_SLEEP).then_some(last.seen)
    }
}

fn time_awake() -> i64 {
    let mut time = 0;
    unsafe { QueryUnbiasedInterruptTime(&raw mut time) };
    time as i64
}

#[cfg(test)]
mod tests {
    use std::ptr::null;
    use std::thread;
    use std::time::Duration;

    use windows_sys::Win32::System::Power::{
        CallNtPowerInformation, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SystemExecutionState,
    };

    use super::*;

    #[test]
    fn hours_asleep_are_told_from_a_long_wait() {
        let mut watch = SleepWatch {
            seen: Moment(5 * SECOND),
            awake: 100 * SECOND,
        };
        let at = |seconds: i64| Moment(seconds * SECOND);
        assert_eq!(watch.start_of_sleep_with(at(6), 101 * SECOND), None);
        assert_eq!(watch.start_of_sleep_with(at(26), 121 * SECOND), None);
        let woken = watch.start_of_sleep_with(at(7_226), 122 * SECOND);
        assert_eq!(woken, Some(at(26)));
        assert_eq!(watch.start_of_sleep_with(at(7_227), 123 * SECOND), None);
    }

    #[test]
    fn real_clocks_agree_while_the_computer_is_awake() {
        let mut watch = SleepWatch::start(Moment::now());
        thread::sleep(Duration::from_millis(100));
        assert_eq!(watch.start_of_sleep(Moment::now()), None);
    }

    #[test]
    fn computer_is_kept_awake_with_and_without_the_display() {
        let mut awake = Awake::new().unwrap();
        assert_ne!(kept_awake() & ES_SYSTEM_REQUIRED, 0);
        for is_wanted in [true, true, false, true] {
            awake.hold_display(is_wanted);
            assert_eq!(awake.holds_display(), is_wanted);
            assert!(!is_wanted || kept_awake() & ES_DISPLAY_REQUIRED != 0);
        }
        forbid_slowing_down();
    }

    fn kept_awake() -> u32 {
        let mut state = 0_u32;
        let place = (&raw mut state).cast();
        let size = size_of_val(&state) as u32;
        let result =
            unsafe { CallNtPowerInformation(SystemExecutionState, null(), 0, place, size) };
        assert_eq!(result, 0);
        state
    }
}

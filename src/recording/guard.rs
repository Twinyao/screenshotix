use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, Builder, JoinHandle};
use std::time::Duration;

use crate::win;

const HUNG_CODE: u8 = 84;
const PULSE: Duration = Duration::from_secs(1);
const MOST_QUIET_PULSES: u32 = 60;
const FAREWELL_PULSES: u32 = 10;
const FAREWELL_POLL: Duration = Duration::from_millis(20);

#[derive(Default)]
pub struct Guard {
    is_on: AtomicBool,
    quiet_pulses: AtomicU32,
}

impl Guard {
    pub fn start(self: &Arc<Self>) -> io::Result<()> {
        self.watch(PULSE, || win::end_process(HUNG_CODE))
    }

    fn watch(
        self: &Arc<Self>,
        pulse: Duration,
        on_hang: impl FnOnce() + Send + 'static,
    ) -> io::Result<()> {
        self.expect_progress();
        let guard = Arc::clone(self);
        Builder::new().spawn(move || {
            while !guard.is_overdue() {
                thread::sleep(pulse);
            }
            on_hang();
        })?;
        Ok(())
    }

    pub fn expect_progress(&self) {
        if !self.is_on.load(Ordering::Relaxed) {
            self.note_progress();
            self.is_on.store(true, Ordering::Release);
        }
    }

    pub fn note_progress(&self) {
        self.quiet_pulses.store(0, Ordering::Relaxed);
    }

    pub fn rest(&self) {
        self.is_on.store(false, Ordering::Relaxed);
    }

    pub fn see_off(&self, threads: &[JoinHandle<()>]) {
        self.note_progress();
        while threads.iter().any(|thread| !thread.is_finished())
            && self.quiet_pulses.load(Ordering::Relaxed) <= FAREWELL_PULSES
        {
            thread::sleep(FAREWELL_POLL);
        }
    }

    fn is_overdue(&self) -> bool {
        let is_on = self.is_on.load(Ordering::Acquire);
        let quiet_pulses = self.quiet_pulses.fetch_add(1, Ordering::Relaxed);
        is_on && quiet_pulses >= MOST_QUIET_PULSES
    }
}

#[cfg(test)]
pub mod testing {
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    const SHORT_PULSE: Duration = Duration::from_millis(5);

    pub fn quick_guard() -> (Arc<Guard>, Receiver<()>) {
        let (sender, hangs) = channel();
        let guard = Arc::new(Guard::default());
        let on_hang = move || sender.send(()).unwrap();
        guard.watch(SHORT_PULSE, on_hang).unwrap();
        (guard, hangs)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Instant;

    use super::testing::quick_guard;
    use super::*;

    const POLL: Duration = Duration::from_millis(5);
    const PATIENCE: Duration = Duration::from_secs(20);
    const LONGER_THAN_THE_LIMIT: Duration = Duration::from_millis(900);

    #[test]
    fn hang_of_the_start_is_noticed() {
        let (_guard, hangs) = quick_guard();
        hangs.recv_timeout(PATIENCE).unwrap();
    }

    #[test]
    fn hang_is_noticed_only_while_progress_is_expected() {
        let (guard, hangs) = quick_guard();
        guard.rest();
        assert!(hangs.recv_timeout(LONGER_THAN_THE_LIMIT).is_err());
        guard.expect_progress();
        guard.rest();
        assert!(hangs.recv_timeout(LONGER_THAN_THE_LIMIT).is_err());
        guard.expect_progress();
        hangs.recv_timeout(PATIENCE).unwrap();
    }

    #[test]
    fn progress_puts_the_end_off() {
        let (guard, hangs) = quick_guard();
        let start = Instant::now();
        while start.elapsed() < LONGER_THAN_THE_LIMIT {
            guard.note_progress();
            thread::sleep(POLL);
        }
        assert!(hangs.try_recv().is_err());
    }

    #[test]
    fn thread_is_waited_for_as_long_as_it_makes_progress() {
        let (guard, _hangs) = quick_guard();
        let writing = thread::spawn({
            let guard = Arc::clone(&guard);
            move || {
                let start = Instant::now();
                while start.elapsed() < LONGER_THAN_THE_LIMIT {
                    guard.note_progress();
                    thread::sleep(POLL);
                }
            }
        });
        let threads = [writing];
        guard.see_off(&threads);
        assert!(threads[0].is_finished());
    }

    #[test]
    fn hanging_thread_is_left_behind() {
        let (guard, _hangs) = quick_guard();
        let (_release, held) = channel::<()>();
        let threads = [thread::spawn(move || assert!(held.recv().is_err()))];
        guard.see_off(&threads);
        assert!(!threads[0].is_finished());
    }
}

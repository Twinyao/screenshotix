use std::sync::OnceLock;

use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::WindowsAndMessaging::GetMessageTime;

pub const SECOND: i64 = 10_000_000;
pub const MILLISECOND: i64 = SECOND / 1_000;
pub const SOUND_RATE: i64 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment(pub i64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct MediaTime(pub i64);

impl Moment {
    pub fn now() -> Self {
        let mut ticks = 0;
        unsafe { QueryPerformanceCounter(&raw mut ticks) };
        Self::of_counter(ticks)
    }

    pub fn of_message() -> Self {
        let waited = unsafe { GetTickCount().wrapping_sub(GetMessageTime() as u32) };
        Self(Self::now().0 - i64::from(waited) * MILLISECOND)
    }

    pub fn of_counter(ticks: i64) -> Self {
        static FREQUENCY: OnceLock<i64> = OnceLock::new();
        let frequency = *FREQUENCY.get_or_init(|| {
            let mut frequency = 0;
            unsafe { QueryPerformanceFrequency(&raw mut frequency) };
            frequency
        });
        Self::from_counter(ticks, frequency)
    }

    fn from_counter(ticks: i64, frequency: i64) -> Self {
        Self((i128::from(ticks) * i128::from(SECOND) / i128::from(frequency)) as i64)
    }
}

#[derive(Clone, Copy, Debug)]
struct Gap {
    from: Moment,
    to: Option<Moment>,
}

#[derive(Debug)]
pub struct Timeline {
    origin: Moment,
    gaps: Vec<Gap>,
    end: Option<Moment>,
}

impl Timeline {
    pub fn start(origin: Moment) -> Self {
        Self {
            origin,
            gaps: Vec::new(),
            end: None,
        }
    }

    pub fn is_paused(&self) -> bool {
        self.gaps.last().is_some_and(|gap| gap.to.is_none())
    }

    pub fn pause(&mut self, at: Moment) {
        if !self.is_paused() && self.end.is_none() {
            let earliest = self
                .gaps
                .last()
                .and_then(|gap| gap.to)
                .unwrap_or(self.origin);
            self.gaps.push(Gap {
                from: at.max(earliest),
                to: None,
            });
        }
    }

    pub fn resume(&mut self, at: Moment) {
        if let Some(gap) = self.gaps.last_mut().filter(|gap| gap.to.is_none()) {
            gap.to = Some(at.max(gap.from));
        }
    }

    pub fn stop(&mut self, at: Moment) {
        self.end.get_or_insert(at.max(self.origin));
    }

    pub fn elapsed(&self, now: Moment) -> MediaTime {
        let now = self.end.map_or(now, |end| now.min(end)).max(self.origin);
        let paused: i64 = self
            .gaps
            .iter()
            .filter(|gap| gap.from < now)
            .map(|gap| gap.to.map_or(now, |to| to.min(now)).0 - gap.from.0)
            .sum();
        MediaTime(now.0 - self.origin.0 - paused)
    }

    pub fn place(&self, at: Moment) -> Option<MediaTime> {
        let is_outside = at < self.origin || self.end.is_some_and(|end| at >= end);
        let is_in_gap = self
            .gaps
            .iter()
            .any(|gap| at >= gap.from && gap.to.is_none_or(|to| at < to));
        (!is_outside && !is_in_gap).then(|| self.elapsed(at))
    }

    pub fn moment_of(&self, time: MediaTime) -> Option<Moment> {
        let mut at = self.origin.0 + time.0;
        for gap in &self.gaps {
            if at < gap.from.0 {
                break;
            }
            at += gap.to?.0 - gap.from.0;
        }
        Some(Moment(at))
    }
}

#[derive(Debug)]
pub struct Pacer {
    rate: i64,
    next: i64,
}

impl Pacer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate: rate.into(),
            next: 0,
        }
    }

    pub fn time_of(&self, index: i64) -> MediaTime {
        MediaTime((i128::from(index) * i128::from(SECOND) / i128::from(self.rate)) as i64)
    }

    pub fn next_time(&self) -> MediaTime {
        self.time_of(self.next)
    }

    pub fn take(&mut self, now: MediaTime) -> Option<MediaTime> {
        if now < self.next_time() {
            return None;
        }
        let mut index = (i128::from(now.0) * i128::from(self.rate) / i128::from(SECOND)) as i64;
        if self.time_of(index + 1) <= now {
            index += 1;
        }
        self.next = index + 1;
        Some(self.time_of(index))
    }
}

pub fn sound_frame(time: MediaTime) -> i64 {
    ((i128::from(time.0) * i128::from(SOUND_RATE) + i128::from(SECOND / 2)) / i128::from(SECOND))
        as i64
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    const fn at(milliseconds: i64) -> Moment {
        Moment(5_000 * SECOND + milliseconds * 10_000)
    }

    const fn ms(milliseconds: i64) -> MediaTime {
        MediaTime(milliseconds * 10_000)
    }

    fn ticks(duration: Duration) -> i64 {
        duration.as_nanos() as i64 / 100
    }

    #[test]
    fn pause_leaves_no_hole_and_late_packets_keep_their_place() {
        let mut line = Timeline::start(at(0));
        line.pause(at(1_000));
        assert_eq!(line.elapsed(at(4_000)), ms(1_000));
        line.resume(at(6_000));
        assert_eq!(line.place(at(990)), Some(ms(990)));
        assert_eq!(line.place(at(3_000)), None);
        assert_eq!(line.place(at(6_000)), Some(ms(1_000)));
        assert_eq!(line.place(at(6_500)), Some(ms(1_500)));
        assert_eq!(line.place(at(-1)), None);
    }

    #[test]
    fn stop_cuts_every_source_at_one_moment() {
        let mut line = Timeline::start(at(0));
        line.stop(at(2_000));
        line.stop(at(9_000));
        assert_eq!(line.place(at(1_999)), Some(ms(1_999)));
        assert_eq!(line.place(at(2_000)), None);
        assert_eq!(line.elapsed(at(60_000)), ms(2_000));
    }

    #[test]
    fn stop_during_a_pause_ends_where_the_pause_began() {
        let mut line = Timeline::start(at(0));
        line.pause(at(1_000));
        line.stop(at(5_000));
        assert_eq!(line.elapsed(at(8_000)), ms(1_000));
    }

    #[test]
    fn grid_goes_on_after_a_pause_without_a_step() {
        let mut line = Timeline::start(at(0));
        let mut pacer = Pacer::new(60);
        let mut times = Vec::new();
        for millisecond in 0..3_000 {
            if millisecond == 1_005 {
                line.pause(at(millisecond));
            }
            if millisecond == 2_013 {
                line.resume(at(millisecond));
            }
            if !line.is_paused() {
                times.extend(pacer.take(line.elapsed(at(millisecond))));
            }
        }
        let grid = (0..).map(|index| pacer.time_of(index));
        assert!(times.len() > 100);
        assert!(times.iter().copied().eq(grid.take(times.len())));
        assert_eq!(line.moment_of(ms(1_010)), Some(at(2_018)));
        assert_eq!(line.moment_of(ms(1_000)), Some(at(1_000)));
    }

    #[test]
    fn late_thread_skips_slots_instead_of_a_burst() {
        let mut pacer = Pacer::new(60);
        let taken = [0, 100, 101, 117].map(|now| pacer.take(ms(now)));
        let shown = [Some(0), Some(6), None, Some(7)];
        assert_eq!(taken, shown.map(|index| Some(pacer.time_of(index?))));
    }

    #[test]
    fn every_rate_is_exact_after_ten_hours() {
        for rate in [10, 15, 20, 30, 60, 120, 144, 240] {
            let mut pacer = Pacer::new(rate);
            let hours = 36_000 * i64::from(rate);
            assert_eq!(pacer.time_of(hours), MediaTime(36_000 * SECOND));
            for index in 0..hours.min(500_000) {
                let time = pacer.take(pacer.next_time()).unwrap();
                assert_eq!(time, pacer.time_of(index));
            }
        }
        assert_eq!(sound_frame(MediaTime(36_000 * SECOND)), 36_000 * SOUND_RATE);
    }

    #[test]
    fn clock_of_the_moments_runs_like_the_one_of_the_system() {
        let outer = Instant::now();
        let start = Moment::now();
        let inner = Instant::now();
        thread::sleep(Duration::from_millis(20));
        let shortest = ticks(inner.elapsed());
        let measured = Moment::now().0 - start.0;
        let longest = ticks(outer.elapsed());
        assert!((shortest - 1..=longest + 1).contains(&measured));
    }

    #[test]
    fn counter_of_any_frequency_does_not_overflow() {
        let year = 365 * 86_400;
        for frequency in [3_125_000, 10_000_000, 24_000_000, 3_000_000_000] {
            assert_eq!(
                Moment::from_counter(year * frequency, frequency),
                Moment(year * SECOND)
            );
        }
    }
}

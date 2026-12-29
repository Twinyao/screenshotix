use std::collections::VecDeque;

use crate::recording::timeline::Moment;

const MOST_PICTURES: usize = 6;

pub struct Ring<T> {
    frame: i64,
    phase: i64,
    made: usize,
    free: Vec<T>,
    waiting: VecDeque<(Moment, T)>,
    shown: Option<T>,
}

impl<T> Ring<T> {
    pub fn new(frame: i64) -> Self {
        Self {
            frame,
            phase: 0,
            made: 0,
            free: Vec::with_capacity(MOST_PICTURES),
            waiting: VecDeque::with_capacity(MOST_PICTURES),
            shown: None,
        }
    }

    pub const fn set_frame(&mut self, frame: i64) {
        self.frame = frame;
    }

    pub fn take(&mut self) -> Option<T> {
        if let Some(picture) = self.free.pop() {
            return Some(picture);
        }
        if self.made < MOST_PICTURES {
            self.made += 1;
            return None;
        }
        self.waiting.pop_front().map(|(_, picture)| picture)
    }

    pub fn put(&mut self, time: Moment, picture: T) {
        let slot = self.slot_of(time);
        let is_replaced = self
            .waiting
            .back()
            .is_some_and(|(latest, _)| self.slot_of(*latest) == slot);
        if is_replaced {
            self.free
                .extend(self.waiting.pop_back().map(|(_, old)| old));
        }
        self.waiting.push_back((time, picture));
    }

    pub fn has_picture(&self) -> bool {
        self.shown.is_some() || self.is_waiting()
    }

    pub fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub const fn shown(&self) -> Option<&T> {
        self.shown.as_ref()
    }

    pub fn advance(&mut self, not_after: Moment) -> bool {
        self.phase = not_after.0.rem_euclid(self.frame);
        let count = self
            .waiting
            .iter()
            .rposition(|(time, _)| *time <= not_after)
            .map_or(0, |place| place + 1);
        for (_, next) in self.waiting.drain(..count) {
            self.free.extend(self.shown.replace(next));
        }
        count > 0
    }

    const fn slot_of(&self, time: Moment) -> i64 {
        (time.0 - self.phase - 1).div_euclid(self.frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::timeline::SECOND;

    fn write(ring: &mut Ring<i64>, time: i64) {
        ring.take();
        ring.put(Moment(time), time);
    }

    fn look(ring: &mut Ring<i64>, time: i64) -> (bool, Option<i64>) {
        (ring.advance(Moment(time)), ring.shown().copied())
    }

    #[test]
    fn newest_picture_not_later_than_the_moment_is_shown() {
        let mut ring = Ring::new(100);
        assert_eq!(look(&mut ring, 50), (false, None));
        assert!(!ring.has_picture());
        for time in [110, 130, 130, 160, 290] {
            write(&mut ring, time);
        }
        assert!(ring.has_picture());
        assert_eq!(look(&mut ring, 150), (true, Some(130)));
        assert_eq!(look(&mut ring, 159), (false, Some(130)));
        assert_eq!(look(&mut ring, 160), (true, Some(160)));
        assert_eq!(look(&mut ring, 900), (true, Some(290)));
        assert_eq!(look(&mut ring, 999), (false, Some(290)));
    }

    #[test]
    fn last_change_before_a_still_screen_is_never_lost() {
        let mut ring = Ring::new(1_000);
        for time in 0..500 {
            write(&mut ring, time);
        }
        assert_eq!(look(&mut ring, i64::MAX), (true, Some(499)));
        for time in 600..5_000 {
            write(&mut ring, time);
        }
        assert_eq!(look(&mut ring, 6_000), (true, Some(4_999)));
    }

    #[test]
    fn picture_after_a_long_pause_is_not_an_old_one() {
        let mut ring = Ring::new(1_000);
        for time in 0..90_000 {
            write(&mut ring, time);
            if time == 5_000 {
                look(&mut ring, 4_000);
            }
        }
        let (is_new, shown) = look(&mut ring, 88_300);
        assert!(is_new);
        assert!((87_300..=88_300).contains(&shown.unwrap()));
    }

    #[test]
    fn shown_picture_is_never_given_away_and_no_more_are_made() {
        let mut ring = Ring::new(15);
        let mut made = 0;
        for time in 0..100 {
            let picture = ring.take().unwrap_or_else(|| {
                made += 1;
                made
            });
            assert_ne!(ring.shown(), Some(&picture));
            ring.put(Moment(time * 10), picture);
            if time % 7 == 0 {
                ring.advance(Moment(time * 10 - 25));
            }
        }
        assert_eq!(made, MOST_PICTURES);
    }

    #[test]
    fn slots_follow_an_encoder_that_is_slower_than_the_capture() {
        let (refresh, frame) = (SECOND / 240, SECOND / 60);
        let mut ring = Ring::new(refresh);
        let mut written = 0;
        let mut write_until = |ring: &mut Ring<i64>, now| {
            while written * refresh <= now + refresh {
                write(ring, written * refresh);
                written += 1;
            }
        };
        write_until(&mut ring, SECOND);
        ring.set_frame(frame);
        look(&mut ring, SECOND);
        for slot in 1..600 {
            let now = SECOND + 777 + slot * frame;
            write_until(&mut ring, now);
            let moment = now - frame;
            let wanted = moment / refresh * refresh;
            assert_eq!(look(&mut ring, moment).1, Some(wanted), "{slot}");
        }
    }

    #[test]
    fn every_slot_gets_exactly_its_picture_at_every_rate() {
        for refresh in [41_667, 69_444, 166_667] {
            for fps in [10, 15, 20, 30, 60, 120, 144, 240] {
                let mut ring = Ring::new(SECOND / fps);
                let mut written = 0;
                for slot in 2..600 {
                    let now = 7_777 + slot * SECOND / fps;
                    while written * refresh <= now + refresh {
                        write(&mut ring, written * refresh);
                        written += 1;
                    }
                    let moment = 7_777 + (slot - 1) * SECOND / fps;
                    let wanted = moment / refresh * refresh;
                    let late = wanted - look(&mut ring, moment).1.unwrap();
                    let most = if slot < 5 { SECOND / fps } else { 0 };
                    assert!((0..=most).contains(&late), "{refresh} {fps} {slot}");
                }
            }
        }
    }
}

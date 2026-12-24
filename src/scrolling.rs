use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;
use std::{io, mem, thread};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
    VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETWHEELSCROLLLINES, SetCursorPos, SystemParametersInfoW, WHEEL_DELTA,
};

use crate::capture;
use crate::geometry::Bounds;
use crate::picture::{PIXEL_BYTES, Picture};

const SCROLLBAR: usize = 48;
const STRIPS: usize = 16;
const FEWEST_MATCHES: i64 = 12;
const FULL_WEIGHT: i64 = 3;
const COLOR_TOLERANCE: u8 = 5;
const LINE_PIXELS: f32 = 40.0;
const USUAL_LINES: u32 = 3;
const SETTLE_PAUSE: Duration = Duration::from_millis(60);
const SETTLE_CHECKS: usize = 15;
const CHECKS_PER_TURN: usize = 4;
const IDLE_CHECKS: usize = 2 * CHECKS_PER_TURN;
const START_PAUSE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Strip {
    print: u64,
    color: [u8; 3],
    is_plain: bool,
}

impl Strip {
    fn is_similar(&self, other: &Self) -> bool {
        let mut channels = self.color.iter().zip(other.color);
        channels.all(|(one, two)| one.abs_diff(two) <= COLOR_TOLERANCE)
    }
}

type Row = [Strip; STRIPS];

struct Roll {
    picture: Picture,
    last: Vec<Row>,
    taken_from: usize,
    covered: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Grown,
    Unchanged,
    Lost,
    Full,
}

impl Roll {
    fn new(frame: Picture) -> Self {
        let height = frame.height as usize;
        Self {
            last: rows(&frame),
            picture: frame,
            taken_from: height,
            covered: vec![0; height],
        }
    }

    fn add(&mut self, frame: &Picture) -> Step {
        let next = rows(frame);
        if next == self.last {
            return Step::Unchanged;
        }
        let header = same_rows(self.last.iter(), next.iter());
        let footer = same_rows(self.last.iter().rev(), next.iter().rev());
        let end = next.len() - footer;
        let (before, now) = (&self.last[header..end], &next[header..end]);
        let shift = shift_by_prints(before, now).or_else(|| shift_by_colors(before, now));
        let Some(shift) = shift else {
            let is_still = header + footer > next.len() / 2;
            return if is_still {
                Step::Unchanged
            } else {
                Step::Lost
            };
        };
        if shift == 0 {
            return Step::Unchanged;
        }
        if self.picture.height + shift as u32 > Picture::MAX_SIDE {
            return Step::Full;
        }
        let covered = covered_strips(before, now, shift);
        for (total, strips) in self.covered[header..end].iter_mut().zip(&covered) {
            *total += strips;
        }
        self.taken_from = header + self.cleanest_start(header, &covered, shift);
        let row = frame.row_bytes();
        let top = self.picture.height as usize + shift - next.len();
        self.picture.pixels.truncate((top + self.taken_from) * row);
        self.picture
            .pixels
            .extend_from_slice(&frame.pixels[self.taken_from * row..]);
        self.picture.height += shift as u32;
        self.last = next;
        Step::Grown
    }

    fn cleanest_start(&self, header: usize, covered: &[usize], shift: usize) -> usize {
        let total = &self.covered[header..header + covered.len()];
        let kept = (self.taken_from + shift).saturating_sub(header);
        let lowest = covered.len() - shift;
        let cleanest = (0..=lowest).min_by_key(|start| {
            let end = start + shift;
            let taken: usize = total[*start..end].iter().sum();
            let left: usize = covered[kept.min(end)..end].iter().sum();
            (taken + left, start.abs_diff(lowest / 2))
        });
        cleanest.unwrap_or_default()
    }
}

pub fn capture(bounds: &Bounds) -> io::Result<Picture> {
    take_escape();
    let previous = capture::cursor();
    unsafe { SetCursorPos(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2) };
    thread::sleep(START_PAUSE);
    let result = scroll_through(bounds);
    unsafe { SetCursorPos(previous.x, previous.y) };
    result
}

fn scroll_through(bounds: &Bounds) -> io::Result<Picture> {
    let mut roll = Roll::new(settled(bounds)?);
    let (_, scale) = capture::screen_with_cursor();
    let notches = notches_for(bounds.height, scale, lines_per_notch());
    let mut idle = 0;
    while idle < IDLE_CHECKS && !take_escape() {
        if idle % CHECKS_PER_TURN == 0 {
            turn_wheel(notches);
        }
        let Ok(frame) = settled(bounds) else {
            break;
        };
        match roll.add(&frame) {
            Step::Grown => idle = 0,
            Step::Unchanged => idle += 1,
            Step::Lost | Step::Full => break,
        }
    }
    Ok(roll.picture)
}

fn settled(bounds: &Bounds) -> io::Result<Picture> {
    let mut frame = capture::grab(bounds, false)?;
    for _ in 0..SETTLE_CHECKS {
        thread::sleep(SETTLE_PAUSE);
        let next = capture::grab(bounds, false)?;
        if next == frame {
            break;
        }
        frame = next;
    }
    Ok(frame)
}

fn lines_per_notch() -> u32 {
    let mut lines = USUAL_LINES;
    let place = (&raw mut lines).cast();
    unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, place, 0) };
    lines
}

fn notches_for(height: i32, scale: f32, lines: u32) -> i32 {
    let notch = LINE_PIXELS * scale * lines.max(1) as f32;
    (height as f32 / 2.0 / notch).max(1.0) as i32
}

fn turn_wheel(notches: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: (-(WHEEL_DELTA as i32) * notches) as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(1, &raw const input, size_of::<INPUT>() as i32) };
}

fn take_escape() -> bool {
    unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE)) != 0 }
}

fn rows(frame: &Picture) -> Vec<Row> {
    let row_bytes = frame.row_bytes();
    let scrollbar = SCROLLBAR * PIXEL_BYTES;
    let compared = if row_bytes > scrollbar * 4 {
        row_bytes - scrollbar
    } else {
        row_bytes
    };
    let strip_bytes = (compared / PIXEL_BYTES).div_ceil(STRIPS) * PIXEL_BYTES;
    frame
        .rows()
        .map(|row| {
            let mut strips = row[..compared].chunks(strip_bytes);
            std::array::from_fn(|_| strip(strips.next().unwrap_or_default()))
        })
        .collect()
}

fn strip(pixels: &[u8]) -> Strip {
    let mut hasher = DefaultHasher::new();
    pixels.hash(&mut hasher);
    let shifted = pixels.get(PIXEL_BYTES..).unwrap_or_default();
    Strip {
        print: hasher.finish(),
        color: average_color(pixels),
        is_plain: pixels.starts_with(shifted),
    }
}

fn average_color(pixels: &[u8]) -> [u8; 3] {
    let pixels = pixels.as_chunks::<PIXEL_BYTES>().0;
    let count = pixels.len().max(1) as u32;
    std::array::from_fn(|channel| {
        let sum: u32 = pixels.iter().map(|pixel| u32::from(pixel[channel])).sum();
        (sum / count) as u8
    })
}

fn same_rows<'a>(
    first: impl Iterator<Item = &'a Row>,
    second: impl Iterator<Item = &'a Row>,
) -> usize {
    first
        .zip(second)
        .take_while(|(one, two)| one == two)
        .count()
}

fn shift_by_prints(last: &[Row], next: &[Row]) -> Option<usize> {
    let mut votes = vec![0; last.len()];
    for strip in 0..STRIPS {
        let before = unique_places(last, strip);
        for (print, row) in unique_places(next, strip) {
            let moved = before.get(&print).and_then(|old| old.checked_sub(row));
            if let Some(shift) = moved.filter(|shift| *shift > 0) {
                votes[shift] += 1;
            }
        }
    }
    let shift = (0..votes.len()).max_by_key(|shift| votes[*shift])?;
    let best = mem::take(&mut votes[shift]);
    let second = votes.into_iter().max()?;
    (best > STRIPS.max(2 * second)).then_some(shift)
}

fn unique_places(rows: &[Row], strip: usize) -> HashMap<u64, usize> {
    let mut places = HashMap::new();
    for (row, strips) in rows.iter().enumerate() {
        places
            .entry(strips[strip].print)
            .and_modify(|place| *place = None)
            .or_insert(Some(row));
    }
    places
        .into_iter()
        .filter_map(|(print, row)| Some((print, row?)))
        .collect()
}

fn covered_strips(last: &[Row], next: &[Row], shift: usize) -> Vec<usize> {
    let doubts = |row: usize, strip: usize| {
        let (before, now) = (&last[row][strip], &next[row][strip]);
        let newer = row
            .checked_sub(shift)
            .map(|newer| &next[newer][strip] == before);
        let older = last.get(row + shift).map(|older| &older[strip] == now);
        let pairs = [newer, older];
        if pairs.contains(&Some(true)) || !before.is_similar(now) {
            return 0;
        }
        pairs.iter().flatten().count()
    };
    (0..next.len())
        .map(|row| (0..STRIPS).map(|strip| doubts(row, strip)).sum())
        .collect()
}

fn shift_by_colors(last: &[Row], next: &[Row]) -> Option<usize> {
    let is_moving: [bool; STRIPS] = std::array::from_fn(|strip| {
        let mut pairs = last.iter().zip(next);
        pairs.any(|(one, two)| one[strip] != two[strip])
    });
    (0..next.len())
        .filter_map(|shift| {
            let score = score(&last[shift..], &next[..next.len() - shift], &is_moving)?;
            Some((score, shift))
        })
        .max_by_key(|(score, shift)| (*score, std::cmp::Reverse(*shift)))
        .map(|(_, shift)| shift)
}

fn score(last: &[Row], next: &[Row], is_moving: &[bool; STRIPS]) -> Option<i64> {
    let (mut matched, mut mismatched, mut score) = (0, 0, 0);
    let pairs = last.iter().flatten().zip(next.iter().flatten());
    for ((one, two), _) in pairs
        .zip(is_moving.iter().cycle())
        .filter(|(_, is_moving)| **is_moving)
    {
        if !one.is_similar(two) {
            mismatched += 1;
            score -= FULL_WEIGHT;
        } else if !one.is_plain && !two.is_plain {
            matched += 1;
            score += if one == two { FULL_WEIGHT } else { 1 };
        }
    }
    let is_reliable = matched >= FEWEST_MATCHES && matched > mismatched;
    is_reliable.then_some(score)
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;

    const WIDTH: u32 = 200;
    const VIEW: u32 = 300;
    const HEADER: u32 = 40;
    const FOOTER: u32 = 25;
    const DARK: [u8; 4] = [60, 40, 30, 255];

    fn page_pixel(x: u32, y: u32) -> [u8; 4] {
        let line = y / 20;
        let is_text = y % 20 < 11 && (x * 7 + line * line * 13 + y % 20 * x) % 101 < 37;
        if is_text { [20, 20, 20, 255] } else { [255; 4] }
    }

    fn view(offset: u32, is_framed: bool) -> Picture {
        let pixels = (0..VIEW)
            .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let is_header = is_framed && y < HEADER;
                let is_footer = is_framed && y >= VIEW - FOOTER;
                let is_scrollbar = x > WIDTH - 10 && y.abs_diff(offset / 5) < 20;
                match (is_header, is_footer, is_scrollbar) {
                    (true, _, _) => [(x % 90) as u8, 200, 0, 255],
                    (_, true, _) => [0, (x % 70) as u8, 200, 255],
                    (_, _, true) => [90, 90, 90, 255],
                    _ => page_pixel(x, y + offset),
                }
            })
            .collect();
        Picture::new(WIDTH, VIEW, pixels)
    }

    fn painted(
        mut frame: Picture,
        xs: Range<u32>,
        ys: Range<u32>,
        color: impl Fn(u32, u32) -> [u8; 4],
    ) -> Picture {
        for y in ys {
            for x in xs.clone() {
                let start = ((WIDTH * y + x) * 4) as usize;
                frame.pixels[start..start + 4].copy_from_slice(&color(x, y));
            }
        }
        frame
    }

    fn rolled(frame: impl Fn(u32) -> Picture, offsets: &[u32]) -> Roll {
        let mut roll = Roll::new(frame(0));
        for offset in offsets {
            assert_eq!(roll.add(&frame(*offset)), Step::Grown, "{offset}");
            assert_eq!(roll.picture.height, VIEW + offset);
        }
        roll
    }

    fn assert_page(picture: &Picture, rows: Range<u32>) {
        for y in rows {
            for x in [20, 50, 100, 165] {
                assert_eq!(picture.pixel(x, y), page_pixel(x, y), "{x} {y}");
            }
        }
    }

    #[test]
    fn frames_are_joined_without_seams() {
        let mut roll = rolled(|offset| view(offset, false), &[100, 217, 350, 360]);
        assert_eq!(roll.add(&view(360, false)), Step::Unchanged);
        assert_page(&roll.picture, 0..VIEW + 360);
    }

    #[test]
    fn fixed_header_and_footer_are_not_repeated() {
        let mut roll = rolled(|offset| view(offset, true), &[100, 217, 350, 360]);
        assert_eq!(roll.add(&view(360, true)), Step::Unchanged);
        let picture = roll.picture;
        assert_page(&picture, HEADER..picture.height - FOOTER);
        assert_eq!(picture.pixel(50, 5), [50, 200, 0, 255]);
        assert_eq!(picture.pixel(50, picture.height - 1), [0, 50, 200, 255]);
    }

    #[test]
    fn round_corners_of_the_window_stay_only_at_the_end() {
        const CORNER: u32 = 8;
        let cornered = |offset: u32| {
            painted(
                view(offset, false),
                0..CORNER,
                VIEW - CORNER..VIEW,
                |x, y| {
                    if x + VIEW <= y + CORNER {
                        DARK
                    } else {
                        page_pixel(x, y + offset)
                    }
                },
            )
        };
        let picture = rolled(cornered, &[100, 200, 300]).picture;
        let is_dark = |y: &u32| picture.pixel(0, *y) == DARK;
        let rows: Vec<u32> = (0..picture.height).filter(is_dark).collect();
        assert_eq!(
            rows,
            Vec::from_iter(picture.height - CORNER..picture.height)
        );
    }

    #[test]
    fn button_and_card_over_the_page_stay_only_at_the_end() {
        const BUTTON: Range<u32> = 150..180;
        const CARD: Range<u32> = 190..265;
        let covered = |offset: u32| {
            let frame = painted(view(offset, true), 10..185, CARD, |_, _| DARK);
            painted(frame, 150..180, BUTTON, |_, _| [200, 90, 20, 255])
        };
        let picture = rolled(covered, &[80, 160, 240, 300]).picture;
        assert_page(&picture, HEADER..300 + BUTTON.start);
        assert_eq!(picture.pixel(100, 300 + CARD.start), DARK);
    }

    #[test]
    fn header_that_appears_while_scrolling_leaves_no_trace() {
        let scrolled = |offset: u32| {
            let header = 0..HEADER.min(offset);
            painted(view(offset, false), 0..WIDTH, header, |_, _| DARK)
        };
        let picture = rolled(scrolled, &[100, 200, 300]).picture;
        assert_page(&picture, 0..picture.height);
    }

    #[test]
    fn picture_that_loads_late_takes_its_empty_place() {
        const PHOTO: Range<u32> = 260..340;
        const LOADED: [u8; 4] = [40, 120, 200, 255];
        let loading = |offset: u32| {
            let color = if offset > 0 { LOADED } else { [230; 4] };
            let place = PHOTO.start - offset..(PHOTO.end - offset).min(VIEW);
            painted(view(offset, false), 20..180, place, |_, _| color)
        };
        let picture = rolled(loading, &[100, 200]).picture;
        for y in PHOTO {
            assert_eq!(picture.pixel(100, y), LOADED, "{y}");
        }
    }

    #[test]
    fn different_page_is_not_joined() {
        let mut roll = Roll::new(view(0, false));
        let mut other = view(0, false);
        for (index, value) in other.pixels.iter_mut().enumerate() {
            *value = (index * index / 97) as u8;
        }
        assert_eq!(roll.add(&other), Step::Lost);
        assert_eq!(roll.picture.height, VIEW);
    }

    #[test]
    fn animation_on_a_still_page_is_not_scrolling() {
        let animated = |phase: u32| {
            painted(view(0, true), 60..90, 100..130, |x, y| {
                let [_, green, red, alpha] = page_pixel(x, y);
                [((x + y) * 5 + phase) as u8, green, red, alpha]
            })
        };
        let mut roll = Roll::new(animated(0));
        for phase in [2, 4] {
            assert_eq!(roll.add(&animated(phase)), Step::Unchanged);
        }
        assert_eq!(roll.picture.height, VIEW);
    }

    #[test]
    fn loader_on_a_still_page_does_not_end_the_shot() {
        const LOADER: Range<u32> = 240..VIEW;
        let loading = painted(view(0, false), 0..WIDTH, LOADER, |_, _| [255; 4]);
        let mut roll = Roll::new(loading);
        assert_eq!(roll.add(&view(0, false)), Step::Unchanged);
        assert_eq!(roll.add(&view(100, false)), Step::Grown);
        assert_eq!(roll.picture.height, VIEW + 100);
    }

    #[test]
    fn fixed_bar_with_a_blinking_caret_is_not_repeated() {
        const BAR: Range<u32> = 240..VIEW;
        const CARET: Range<u32> = 270..286;
        let written = |offset: u32| {
            let is_caret_shown = [0, 180].contains(&offset);
            painted(view(offset, false), 0..WIDTH, BAR, |x, y| {
                if is_caret_shown && x == 30 && CARET.contains(&y) {
                    DARK
                } else {
                    [(x % 50) as u8, 220, 220, 255]
                }
            })
        };
        let picture = rolled(written, &[100, 180, 250]).picture;
        assert_page(&picture, 0..250 + BAR.start);
    }

    #[test]
    fn wheel_turns_by_half_of_the_region_with_any_windows_setting() {
        for (height, scale, lines, expected) in [
            (1000, 1.0, 3, 4),
            (1000, 1.25, 3, 3),
            (1000, 1.0, 10, 1),
            (1000, 1.0, u32::MAX, 1),
            (1000, 1.0, 0, 12),
            (100, 1.0, 3, 1),
        ] {
            assert_eq!(notches_for(height, scale, lines), expected, "{lines}");
        }
    }

    #[test]
    fn small_changes_do_not_break_the_joint() {
        let mut roll = Roll::new(view(0, false));
        let next = painted(view(100, false), 0..40, 90..91, |_, _| [77; 4]);
        assert_eq!(roll.add(&next), Step::Grown);
        assert_eq!(roll.picture.height, VIEW + 100);
    }

    #[test]
    fn highlight_under_the_cursor_and_a_fixed_side_menu_do_not_break_the_joint() {
        let decorated = |offset: u32| {
            let menu = |x: u32, y: u32| [(x * 3 + y) as u8, 60, 60, 255];
            let frame = painted(view(offset, false), 0..44, 0..VIEW, menu);
            let row = 100 + offset / 3..180 + offset / 3;
            painted(frame, 70..100, row, |x, y| {
                page_pixel(x, y + offset).map(|value| value ^ 40)
            })
        };
        rolled(decorated, &[90]);
    }

    #[test]
    fn picture_moved_by_a_part_of_a_pixel_is_joined() {
        let photo = |x: f32, y: f32| {
            let wave =
                (x * 0.31).sin() * 50.0 + (y * 0.093).sin() * 60.0 + (y * 0.017).cos() * 40.0;
            [120.0 + wave, 128.0 + wave * 0.5, 100.0 - wave * 0.4, 255.0].map(|value| value as u8)
        };
        let view = |offset: f32| {
            let places = (0..VIEW).flat_map(|y| (0..WIDTH).map(move |x| (x as f32, y as f32)));
            let pixels = places.flat_map(|(x, y)| photo(x, y + offset)).collect();
            Picture::new(WIDTH, VIEW, pixels)
        };
        let mut roll = Roll::new(view(0.0));
        assert_eq!(roll.add(&view(80.4)), Step::Grown);
        assert_eq!(roll.picture.height, VIEW + 80);
    }
}

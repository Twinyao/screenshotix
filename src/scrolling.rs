use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;
use std::{io, thread};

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
const WINDOW_CORNER: usize = 24;
const CARET_STRIPS: usize = 1;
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
        Self {
            last: rows(&frame),
            picture: frame,
        }
    }

    fn add(&mut self, frame: &Picture) -> Step {
        let next = rows(frame);
        if next == self.last {
            return Step::Unchanged;
        }
        let header = same_rows(self.last.iter(), next.iter(), 0);
        let footer = same_rows(self.last.iter().rev(), next.iter().rev(), 0);
        let Some(shift) = shift_between(&self.last, &next, header, footer) else {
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
        let row = frame.row_bytes();
        let first_new = next.len() - footer - shift;
        let bar = same_rows(self.last.iter().rev(), next.iter().rev(), CARET_STRIPS);
        let renewed = (bar - footer + WINDOW_CORNER).min(first_new - header);
        let kept = self.picture.pixels.len() - (footer + renewed) * row;
        self.picture.pixels.truncate(kept);
        self.picture
            .pixels
            .extend_from_slice(&frame.pixels[(first_new - renewed) * row..]);
        self.picture.height += shift as u32;
        self.last = next;
        Step::Grown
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
    allowed_strips: usize,
) -> usize {
    first
        .zip(second)
        .take_while(|(one, two)| {
            let strips = one.iter().zip(*two);
            strips.filter(|(one, two)| one != two).count() <= allowed_strips
        })
        .count()
}

fn shift_between(last: &[Row], next: &[Row], header: usize, footer: usize) -> Option<usize> {
    let end = next.len() - footer;
    let is_moving: [bool; STRIPS] = std::array::from_fn(|strip| {
        let mut pairs = last[header..end].iter().zip(&next[header..end]);
        pairs.any(|(one, two)| one[strip] != two[strip])
    });
    (0..end - header)
        .filter_map(|shift| {
            let score = score(
                &last[header + shift..end],
                &next[header..end - shift],
                &is_moving,
            )?;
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
    use super::*;

    const WIDTH: u32 = 200;
    const VIEW: u32 = 300;
    const HEADER: u32 = 40;
    const FOOTER: u32 = 25;

    fn page_pixel(x: u32, y: u32) -> [u8; 4] {
        let line = y / 20;
        let is_text = y % 20 < 11 && (x * 7 + line * line * 13 + y % 20 * x) % 11 < 4;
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

    fn assert_joined(is_framed: bool) {
        let mut roll = Roll::new(view(0, is_framed));
        for offset in [100, 217, 350, 360] {
            assert_eq!(roll.add(&view(offset, is_framed)), Step::Grown);
        }
        assert_eq!(roll.add(&view(360, is_framed)), Step::Unchanged);
        let picture = roll.picture;
        assert_eq!(picture.height, VIEW + 360);
        let (top, bottom) = if is_framed { (HEADER, FOOTER) } else { (0, 0) };
        for y in top..picture.height - bottom {
            assert_eq!(picture.pixel(50, y), page_pixel(50, y), "{y}");
        }
        if is_framed {
            assert_eq!(picture.pixel(50, 5), [50, 200, 0, 255]);
            assert_eq!(picture.pixel(50, picture.height - 1), [0, 50, 200, 255]);
        }
    }

    #[test]
    fn frames_are_joined_without_seams() {
        assert_joined(false);
    }

    #[test]
    fn fixed_header_and_footer_are_not_repeated() {
        assert_joined(true);
    }

    #[test]
    fn round_corners_of_the_window_stay_only_at_the_end() {
        const CORNER: u32 = 8;
        const DARK: [u8; 4] = [9, 9, 9, 255];
        let cornered = |offset: u32| {
            let mut frame = view(offset, false);
            for y in 0..CORNER {
                for x in 0..=y {
                    let start = ((WIDTH * (VIEW - CORNER + y) + x) * 4) as usize;
                    frame.pixels[start..start + 4].copy_from_slice(&DARK);
                }
            }
            frame
        };
        let mut roll = Roll::new(cornered(0));
        for offset in [100, 200, 300] {
            assert_eq!(roll.add(&cornered(offset)), Step::Grown);
        }
        let picture = roll.picture;
        let is_dark = |y: &u32| picture.pixel(0, *y) == DARK;
        assert_eq!(picture.height, VIEW + 300);
        let rows: Vec<u32> = (0..picture.height).filter(is_dark).collect();
        assert_eq!(
            rows,
            Vec::from_iter(picture.height - CORNER..picture.height)
        );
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
            let mut frame = view(0, true);
            for y in 100..130 {
                for x in 60..90 {
                    let start = ((WIDTH * y + x) * 4) as usize;
                    frame.pixels[start] = ((x + y) * 5 + phase) as u8;
                }
            }
            frame
        };
        let mut roll = Roll::new(animated(0));
        for phase in [2, 4] {
            assert_eq!(roll.add(&animated(phase)), Step::Unchanged);
        }
        assert_eq!(roll.picture.height, VIEW);
    }

    #[test]
    fn loader_on_a_still_page_does_not_end_the_shot() {
        const LOADER: u32 = 60;
        let mut loading = view(0, false);
        let start = (WIDTH * (VIEW - LOADER) * 4) as usize;
        loading.pixels[start..].fill(255);
        let mut roll = Roll::new(loading);
        assert_eq!(roll.add(&view(0, false)), Step::Unchanged);
        assert_eq!(roll.add(&view(100, false)), Step::Grown);
        assert_eq!(roll.picture.height, VIEW + 100);
    }

    #[test]
    fn fixed_bar_with_a_blinking_caret_is_not_repeated() {
        const BAR: u32 = 60;
        let written = |offset: u32, is_caret_shown: bool| {
            let mut frame = view(offset, false);
            for y in VIEW - BAR..VIEW {
                for x in 0..WIDTH {
                    let is_caret = x == 30 && (VIEW - 30..VIEW - 14).contains(&y);
                    let pixel = if is_caret && is_caret_shown {
                        [0, 0, 0, 255]
                    } else {
                        [(x % 50) as u8, 220, 220, 255]
                    };
                    let start = ((WIDTH * y + x) * 4) as usize;
                    frame.pixels[start..start + 4].copy_from_slice(&pixel);
                }
            }
            frame
        };
        let mut roll = Roll::new(written(0, true));
        for (offset, is_caret_shown) in [(100, false), (180, true), (250, false)] {
            let step = roll.add(&written(offset, is_caret_shown));
            assert_eq!(step, Step::Grown, "{offset}");
        }
        let picture = roll.picture;
        assert_eq!(picture.height, VIEW + 250);
        for y in 0..picture.height - BAR {
            assert_eq!(picture.pixel(50, y), page_pixel(50, y), "{y}");
        }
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
        let mut next = view(100, false);
        for x in 0..40 {
            let start = (WIDTH * 90 + x) as usize * 4;
            next.pixels[start] = 77;
        }
        assert_eq!(roll.add(&next), Step::Grown);
        assert_eq!(roll.picture.height, VIEW + 100);
    }

    #[test]
    fn highlight_under_the_cursor_and_a_fixed_side_menu_do_not_break_the_joint() {
        let decorated = |offset: u32, highlighted: std::ops::Range<u32>| {
            let mut frame = view(offset, false);
            for y in 0..VIEW {
                for x in 0..WIDTH {
                    let start = ((WIDTH * y + x) * 4) as usize;
                    if x < 44 {
                        let menu = [(x * 3 + y) as u8, 60, 60, 255];
                        frame.pixels[start..start + 4].copy_from_slice(&menu);
                    } else if (70..100).contains(&x) && highlighted.contains(&y) {
                        frame.pixels[start + 1] ^= 40;
                    }
                }
            }
            frame
        };
        let mut roll = Roll::new(decorated(0, 100..180));
        assert_eq!(roll.add(&decorated(90, 130..210)), Step::Grown);
        assert_eq!(roll.picture.height, VIEW + 90);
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

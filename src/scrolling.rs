use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ptr::null_mut;
use std::time::Duration;
use std::{io, mem, thread};

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOD_NOREPEAT, MOUSEEVENTF_WHEEL, MOUSEINPUT,
    RegisterHotKey, SendInput, UnregisterHotKey, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SPI_GETWHEELSCROLLLINES, SetCursorPos, SystemParametersInfoW, WHEEL_DELTA,
    WindowFromPoint,
};

use crate::capture;
use crate::geometry::Bounds;
use crate::picture::{PIXEL_BYTES, Picture};

const ESCAPE_HOTKEY_ID: i32 = 1;
const SCROLLBAR: usize = 48;
const STRIPS: usize = 16;
const FEWEST_MATCHES: i64 = 12;
const FULL_WEIGHT: i64 = 3;
const COLOR_TOLERANCE: u8 = 5;
const SURE_WEIGHT: usize = 8;
const LIKELY_WEIGHT: usize = 2;
const FRAMES_AHEAD: usize = 8;
const BACKGROUND_SHARE: usize = 8;
const TURNS_PER_REGION: f32 = 3.0;
const WINDOW_EDGE: i32 = 8;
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Trace {
    Moved,
    Repeated,
    Missing,
}

struct Frame {
    picture: Picture,
    rows: Vec<Row>,
    shift: usize,
    fixed: Vec<usize>,
}

struct Roll {
    picture: Picture,
    rows: Vec<Row>,
    fixed: Vec<usize>,
    taken_from: usize,
    waiting: Frame,
    has_wallpaper: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Grown,
    Unchanged,
    Lost,
    Full,
}

impl Roll {
    fn new(picture: Picture) -> Self {
        let height = picture.height as usize;
        Self {
            picture: Picture::new(picture.width, 0, Vec::new()),
            rows: Vec::new(),
            fixed: vec![0; height],
            taken_from: 0,
            waiting: Frame {
                rows: rows(&picture),
                picture,
                shift: height,
                fixed: vec![0; height],
            },
            has_wallpaper: false,
        }
    }

    fn add(&mut self, picture: Picture) -> Step {
        let last = &self.waiting.rows;
        let next = rows(&picture);
        let shift = match shift_between(last, &next) {
            None => return Step::Lost,
            Some(0) => return Step::Unchanged,
            Some(shift) if self.height() + shift > Picture::MAX_SIDE as usize => {
                return Step::Full;
            }
            Some(shift) => shift,
        };
        let fixed = weigh_fixed(last, &next, shift);
        let shifts = [self.waiting.shift, shift];
        self.has_wallpaper |= shows_wallpaper([&self.rows, last, &next], shifts);
        for (total, weight) in self.waiting.fixed.iter_mut().zip(&fixed) {
            *total += weight;
        }
        self.join_waiting();
        let weights = self.fixed.iter().zip(&fixed);
        self.waiting = Frame {
            picture,
            rows: next,
            shift,
            fixed: weights.map(|(seen, weight)| seen / 2 + weight).collect(),
        };
        Step::Grown
    }

    fn finish(mut self) -> Picture {
        self.join_waiting();
        self.picture
    }

    fn height(&self) -> usize {
        self.picture.height as usize + self.waiting.shift
    }

    fn join_waiting(&mut self) {
        let start = self.cleanest_start();
        let height = self.height();
        let frame = &mut self.waiting;
        let row = frame.picture.row_bytes();
        let kept = (height - frame.rows.len() + start) * row;
        self.picture.pixels.truncate(kept);
        self.picture
            .pixels
            .extend_from_slice(&frame.picture.pixels[start * row..]);
        self.picture.height = height as u32;
        self.rows = mem::take(&mut frame.rows);
        self.fixed = mem::take(&mut frame.fixed);
        self.taken_from = start;
    }

    fn cleanest_start(&self) -> usize {
        let Frame { shift, fixed, .. } = &self.waiting;
        let lowest = fixed.len() - shift;
        let highest = self.taken_from.saturating_sub(*shift);
        let sum = |weights: &[usize]| weights.iter().sum::<usize>();
        let cost = |start: &usize| {
            let end = start + shift;
            let distance = start.abs_diff(lowest / 2);
            if self.has_wallpaper {
                return distance;
            }
            let visible = sum(&self.fixed[self.taken_from..end]) + sum(&fixed[*start..]);
            distance + visible + FRAMES_AHEAD * sum(&fixed[*start..end])
        };
        (highest..=lowest).min_by_key(cost).unwrap_or(lowest)
    }
}

pub fn capture(bounds: &Bounds) -> io::Result<Picture> {
    take_escape();
    let previous = capture::cursor();
    unsafe { RegisterHotKey(null_mut(), ESCAPE_HOTKEY_ID, MOD_NOREPEAT, VK_ESCAPE.into()) };
    let result = scroll_through(bounds);
    unsafe { UnregisterHotKey(null_mut(), ESCAPE_HOTKEY_ID) };
    move_cursor(previous);
    result
}

fn scroll_through(bounds: &Bounds) -> io::Result<Picture> {
    let middle = POINT {
        x: bounds.x + bounds.width / 2,
        y: bounds.y + bounds.height / 2,
    };
    move_cursor(middle);
    let (_, scale) = capture::screen_with_cursor();
    let notches = notches_for(bounds.height, scale, lines_per_notch());
    let aside = window_edge(middle);
    move_cursor(aside);
    thread::sleep(START_PAUSE);
    let mut roll = Roll::new(settled(bounds)?);
    let mut idle = 0;
    while idle < IDLE_CHECKS && !take_escape() {
        if idle % CHECKS_PER_TURN == 0 {
            move_cursor(middle);
            turn_wheel(notches);
            thread::sleep(SETTLE_PAUSE);
            move_cursor(aside);
        }
        let Ok(frame) = settled(bounds) else {
            break;
        };
        match roll.add(frame) {
            Step::Grown => idle = 0,
            Step::Unchanged => idle += 1,
            Step::Lost | Step::Full => break,
        }
    }
    Ok(roll.finish())
}

fn move_cursor(place: POINT) {
    unsafe { SetCursorPos(place.x, place.y) };
}

fn window_edge(place: POINT) -> POINT {
    let mut window = RECT::default();
    let is_known = unsafe { GetWindowRect(WindowFromPoint(place), &raw mut window) } != 0;
    let x = if is_known {
        window.right - WINDOW_EDGE
    } else {
        place.x
    };
    POINT { x, ..place }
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
    (height as f32 / TURNS_PER_REGION / notch).max(1.0) as i32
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

fn shift_between(last: &[Row], next: &[Row]) -> Option<usize> {
    let header = same_rows(last.iter(), next.iter());
    if header == next.len() {
        return Some(0);
    }
    let footer = same_rows(last.iter().rev(), next.iter().rev());
    let body = header..next.len() - footer;
    let (before, now) = (&last[body.clone()], &next[body]);
    let is_still = header + footer > next.len() / 2;
    shift_by_prints(before, now)
        .or_else(|| shift_by_colors(before, now))
        .or(is_still.then_some(0))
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

fn weigh_fixed(last: &[Row], next: &[Row], shift: usize) -> Vec<usize> {
    let backgrounds = backgrounds(next);
    let weight = |row: usize, strip: usize| {
        let (before, now) = (&last[row][strip], &next[row][strip]);
        let trace = |moved: &Strip, rows: &[Row], place: usize| {
            let found = &rows.get(place)?[strip];
            let is_changed = last[place][strip] != next[place][strip];
            let is_empty = found.is_plain && backgrounds.contains(&found.color);
            match (found == moved, is_changed) {
                (true, true) => Some(Trace::Moved),
                (true, false) => Some(Trace::Repeated),
                (false, _) => (is_changed || is_empty).then_some(Trace::Missing),
            }
        };
        let traces = [
            trace(before, next, row.wrapping_sub(shift)),
            trace(now, last, row + shift),
        ];
        let has = |trace: Trace| traces.contains(&Some(trace));
        if !before.is_similar(now) || has(Trace::Moved) {
            return 0;
        }
        let is_same = before == now && !now.is_plain;
        match (is_same, has(Trace::Missing), has(Trace::Repeated)) {
            (true, true, _) => SURE_WEIGHT,
            (false, true, _) | (true, false, false) => LIKELY_WEIGHT,
            _ => 0,
        }
    };
    (0..next.len())
        .map(|row| (0..STRIPS).map(|strip| weight(row, strip)).sum())
        .collect()
}

fn backgrounds(rows: &[Row]) -> HashSet<[u8; 3]> {
    let mut counts = HashMap::new();
    for strip in rows.iter().flatten().filter(|strip| strip.is_plain) {
        *counts.entry(strip.color).or_insert(0) += 1;
    }
    counts.retain(|_, count| *count > rows.len() * STRIPS / BACKGROUND_SHARE);
    counts.into_keys().collect()
}

fn shows_wallpaper(frames: [&[Row]; 3], shifts: [usize; 2]) -> bool {
    let [first, second, third] = frames;
    let is_uncovered = |row: usize, strip: usize| {
        let still = &first[row][strip];
        let covers = [row, row - shifts[0], row + shifts[1]];
        still == &third[row][strip] && covers.iter().all(|row| &second[*row][strip] != still)
    };
    let uncovered: usize = (shifts[0]..first.len().saturating_sub(shifts[1]))
        .map(|row| {
            (0..STRIPS)
                .filter(|strip| is_uncovered(row, *strip))
                .count()
        })
        .sum();
    uncovered > third.len() / 8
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

    fn rolled(frame: impl Fn(u32) -> Picture, offsets: &[u32]) -> Picture {
        let mut roll = Roll::new(frame(0));
        for offset in offsets {
            assert_eq!(roll.add(frame(*offset)), Step::Grown, "{offset}");
            assert_eq!(roll.height(), (VIEW + offset) as usize);
            assert_eq!(roll.add(frame(*offset)), Step::Unchanged, "{offset}");
        }
        roll.finish()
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
        let picture = rolled(|offset| view(offset, false), &[100, 217, 350, 360]);
        assert_page(&picture, 0..VIEW + 360);
    }

    #[test]
    fn fixed_header_and_footer_are_not_repeated() {
        let picture = rolled(|offset| view(offset, true), &[100, 217, 350, 360]);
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
        let picture = rolled(cornered, &[100, 200, 300]);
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
        let picture = rolled(covered, &[80, 160, 240, 300]);
        assert_page(&picture, HEADER..300 + BUTTON.start);
        assert_eq!(picture.pixel(100, 300 + CARD.start), DARK);
    }

    #[test]
    fn header_that_appears_while_scrolling_leaves_no_trace() {
        let scrolled = |offset: u32| {
            let header = 0..HEADER.min(offset);
            painted(view(offset, false), 0..WIDTH, header, |_, _| DARK)
        };
        let picture = rolled(scrolled, &[100, 200, 300]);
        assert_page(&picture, 0..picture.height);
    }

    #[test]
    fn panel_that_sticks_and_then_leaves_stays_only_in_its_place() {
        const PANEL: Range<u32> = 60..250;
        const STUCK: u32 = 10;
        const PAGE_END: u32 = 460;
        let sticky = |offset: u32| {
            let stuck = (offset + STUCK).clamp(PANEL.start, PAGE_END - PANEL.len() as u32);
            let place = stuck.saturating_sub(offset)..stuck + PANEL.len() as u32 - offset;
            painted(view(offset, false), 100..150, place, |x, y| {
                let [ink, ..] = page_pixel(x, y + offset + 900 - stuck);
                [ink, 90, 90, 255]
            })
        };
        let picture = rolled(sticky, &[80, 160, 240, 320, 400]);
        assert_eq!(picture.pixel(100, PANEL.start + 15), [255, 90, 90, 255]);
        assert_page(&picture, 0..PANEL.start);
        assert_page(&picture, PANEL.end..picture.height);
    }

    #[test]
    fn fixed_bar_under_a_chat_with_a_wallpaper_is_not_repeated() {
        const BAR: Range<u32> = 240..VIEW;
        let chat = |offset: u32| {
            let wallpaper = |x: u32, y: u32| [(150 + (x * 3 + y * 7) % 31) as u8, 210, 180, 255];
            let frame = painted(view(offset, false), 0..WIDTH, 0..VIEW, |x, y| {
                let (message, row) = ((y + offset) / 70, (y + offset) % 70);
                let is_mine = message % 2 == 0;
                let columns = if is_mine { 70..WIDTH } else { 0..110 };
                if row < 45 && columns.contains(&x) {
                    page_pixel(x, y + offset)
                } else {
                    wallpaper(x, y)
                }
            });
            painted(frame, 0..WIDTH, BAR, |_, _| DARK)
        };
        let picture = rolled(chat, &[80, 160, 240, 320, 400]);
        let is_bar = |y: &u32| picture.pixel(100, *y) == DARK;
        let rows: Vec<u32> = (0..picture.height).filter(is_bar).collect();
        assert_eq!(rows, Vec::from_iter(400 + BAR.start..picture.height));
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
        let picture = rolled(loading, &[100, 200]);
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
        assert_eq!(roll.add(other), Step::Lost);
        assert_eq!(roll.finish(), view(0, false));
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
            assert_eq!(roll.add(animated(phase)), Step::Unchanged);
        }
        assert_eq!(roll.finish(), animated(0));
    }

    #[test]
    fn loader_on_a_still_page_does_not_end_the_shot() {
        const LOADER: Range<u32> = 240..VIEW;
        let loading = painted(view(0, false), 0..WIDTH, LOADER, |_, _| [255; 4]);
        let mut roll = Roll::new(loading);
        assert_eq!(roll.add(view(0, false)), Step::Unchanged);
        assert_eq!(roll.add(view(100, false)), Step::Grown);
        assert_eq!(roll.finish().height, VIEW + 100);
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
        let picture = rolled(written, &[100, 180, 250]);
        assert_page(&picture, 0..250 + BAR.start);
    }

    #[test]
    fn wheel_turns_by_a_third_of_the_region_with_any_windows_setting() {
        for (height, scale, lines, expected) in [
            (1300, 1.0, 3, 3),
            (1300, 1.25, 3, 2),
            (1000, 1.0, 10, 1),
            (1000, 1.0, u32::MAX, 1),
            (1000, 1.0, 0, 8),
            (100, 1.0, 3, 1),
        ] {
            assert_eq!(notches_for(height, scale, lines), expected, "{lines}");
        }
    }

    #[test]
    fn small_changes_do_not_break_the_joint() {
        let mut roll = Roll::new(view(0, false));
        let next = painted(view(100, false), 0..40, 90..91, |_, _| [77; 4]);
        assert_eq!(roll.add(next), Step::Grown);
        assert_eq!(roll.finish().height, VIEW + 100);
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
        assert_eq!(roll.add(view(80.4)), Step::Grown);
        assert_eq!(roll.finish().height, VIEW + 80);
    }
}

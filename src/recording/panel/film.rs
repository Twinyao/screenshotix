use super::sheet::{
    CELL_GAP, Font, LARGE_ICON, Look, Mark, Part, Ruler, SMALL_ICON, SQUARE_RADIUS, STRIP_HEIGHT,
    STRIP_PADDING, Sheet, Writer,
};
use super::{Aim, Button, List};
use crate::color::Color;
use crate::geometry::{Area, Point};
use crate::icons::Icon;
use crate::recording::director::State;
use crate::recording::plan::Extent;
use crate::recording::timeline::{MediaTime, SECOND};
use crate::texts::Texts;

const RECORD_DOT: f32 = 12.0;
const STOP_SQUARE: f32 = 13.0;
const TIME_WIDTH: f32 = 128.0;
const TIME_PADDING: f32 = 9.0;
const TIME_GAP: f32 = 8.0;
const QUESTION_WIDTH: f32 = 360.0;
const QUESTION_PADDING: f32 = 17.0;
const QUESTION_LINE: f32 = 20.0;
const QUESTION_GAP: f32 = 12.0;
const QUESTION_HEIGHT: f32 = 100.0;
const ANSWER_GAP: f32 = 6.0;
const WARNING_HEIGHT: f32 = 40.0;
const WARNING_START: f32 = 12.0;
const WARNING_END: f32 = 8.0;
const WARNING_GAP: f32 = 10.0;
const WARNING_BUTTON_HEIGHT: f32 = 26.0;
const WARNING_BUTTON_PADDING: f32 = 10.0;
const BADGE_HEIGHT: f32 = 28.0;
const BADGE_PADDING: f32 = 10.0;
const BADGE_GAP: f32 = 6.0;
const HINT_HEIGHT: f32 = 28.0;
const HINT_PADDING: f32 = 10.0;
const NOTE_RADIUS: f32 = 5.0;

pub struct Progress {
    pub state: State,
    pub time: MediaTime,
    pub bytes: u64,
}

pub const fn aim_icon(aim: Aim) -> Icon {
    match aim {
        Aim::Region => Icon::Frame,
        Aim::Window => Icon::Window,
        Aim::Screen => Icon::Screen,
    }
}

pub const fn aim_name(aim: Aim, texts: &Texts) -> &'static str {
    match aim {
        Aim::Region => texts.modes[0],
        Aim::Window => texts.modes[1],
        Aim::Screen => texts.modes[2],
    }
}

pub fn choosing(
    ruler: &Ruler<'_>,
    hovered: Option<Button>,
    aim: Aim,
    quality: &str,
    is_ready: bool,
) -> Sheet {
    let texts = Texts::current();
    let down = || Part::Icon(Icon::Down, SMALL_ICON);
    let record = if is_ready {
        Look::Yellow
    } else {
        Look::Disabled
    };
    let cells = [
        (
            Button::Close,
            vec![Part::Icon(Icon::Close, LARGE_ICON)],
            Look::Usual,
        ),
        (
            Button::Open(List::Target),
            vec![
                Part::Icon(aim_icon(aim), LARGE_ICON),
                Part::Text(aim_name(aim, texts)),
                down(),
            ],
            Look::Usual,
        ),
        (
            Button::Open(List::Quality),
            vec![Part::Text(quality), down()],
            Look::Usual,
        ),
        (
            Button::Open(List::More),
            vec![Part::Icon(Icon::Gear, LARGE_ICON)],
            Look::Usual,
        ),
        (
            Button::Record,
            vec![Part::Dot(RECORD_DOT), Part::Text(texts.recording.record)],
            record,
        ),
    ];
    strip(Writer::new(ruler, hovered), STRIP_PADDING, &cells)
}

pub fn recording(ruler: &Ruler<'_>, hovered: Option<Button>, progress: &Progress) -> Sheet {
    let texts = &Texts::current().recording;
    let mut writer = Writer::new(ruler, hovered);
    let end = write_progress(&mut writer, progress);
    let pause = if progress.state == State::Paused {
        Icon::Play
    } else {
        Icon::Pause
    };
    let cells = [
        (
            Button::Pause,
            vec![Part::Icon(pause, LARGE_ICON)],
            Look::Usual,
        ),
        (
            Button::Ask,
            vec![Part::Icon(Icon::Trash, LARGE_ICON)],
            Look::Usual,
        ),
        (
            Button::Stop,
            vec![Part::Square(STOP_SQUARE), Part::Text(texts.stop)],
            Look::Yellow,
        ),
    ];
    strip(writer, end + CELL_GAP, &cells)
}

pub fn saving(ruler: &Ruler<'_>) -> Sheet {
    let mut writer = Writer::new(ruler, None);
    let place = (STRIP_PADDING + TIME_PADDING, STRIP_HEIGHT / 2.0);
    let text = Texts::current().recording.saving;
    let end = writer.text(text, Font::BOLD, place, Color::PAPER);
    writer.finish_strip(end + TIME_PADDING)
}

fn strip(mut writer: Writer<'_>, first: f32, cells: &[(Button, Vec<Part<'_>>, Look)]) -> Sheet {
    let mut left = first;
    for (button, parts, look) in cells {
        left = writer.cell(*button, parts, *look, (left, STRIP_PADDING)) + CELL_GAP;
    }
    writer.finish_strip(left - CELL_GAP)
}

fn write_progress(writer: &mut Writer<'_>, progress: &Progress) -> f32 {
    let middle = STRIP_HEIGHT / 2.0;
    let left = STRIP_PADDING + TIME_PADDING;
    let center = Point::new(left + RECORD_DOT / 2.0, middle);
    let dot = Area::centered(center, RECORD_DOT / 2.0);
    match progress.state {
        State::Recording => writer.sheet.marks.push(Mark::Dot {
            area: dot,
            ink: Color::RED.into(),
        }),
        State::Paused => writer.plate(dot, SQUARE_RADIUS, Color::FADED),
        _ => writer.sheet.marks.push(Mark::Dot {
            area: dot,
            ink: Color::FADED.into(),
        }),
    }
    let place = (dot.right + TIME_GAP, middle);
    let end = writer.text(&clock(progress.time), Font::BOLD, place, Color::PAPER);
    let size = Texts::current().recording.file_size(progress.bytes);
    let place = (end + TIME_GAP, middle);
    let end = writer.text(&size, Font::DETAIL, place, Color::FADED);
    (end + TIME_PADDING).max(STRIP_PADDING + TIME_WIDTH)
}

fn clock(time: MediaTime) -> String {
    let seconds = time.0 / SECOND;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

pub fn question(ruler: &Ruler<'_>, hovered: Option<Button>) -> Sheet {
    let texts = Texts::current();
    let mut writer = Writer::new(ruler, hovered);
    let middle = QUESTION_PADDING + QUESTION_LINE / 2.0;
    writer.text(
        texts.recording.delete_question,
        Font::BOLD,
        (QUESTION_PADDING, middle),
        Color::PAPER,
    );
    let top = QUESTION_PADDING + QUESTION_LINE + QUESTION_GAP;
    let mut left = QUESTION_PADDING;
    for (button, text, look) in [
        (Button::Delete, texts.delete, Look::Usual),
        (Button::StartAgain, texts.recording.start_again, Look::Usual),
        (Button::Keep, texts.setup.cancel, Look::Yellow),
    ] {
        left = writer.cell(button, &[Part::Text(text)], look, (left, top)) + ANSWER_GAP;
    }
    writer.finish_plate(QUESTION_WIDTH, QUESTION_HEIGHT)
}

pub fn warning(
    ruler: &Ruler<'_>,
    hovered: Option<Button>,
    text: &str,
    is_dismissible: bool,
) -> Sheet {
    let understood = Texts::current().recording.understood;
    let middle = WARNING_HEIGHT / 2.0;
    let mut writer = Writer::new(ruler, hovered);
    let text_width = ruler(text, Font::SMALL);
    let button_width = ruler(understood, Font::SMALL_BOLD) + 2.0 * WARNING_BUTTON_PADDING;
    let end = WARNING_START + text_width;
    let width = if is_dismissible {
        end + WARNING_GAP + button_width + WARNING_END
    } else {
        end + WARNING_START
    };
    note(&mut writer, width, WARNING_HEIGHT, Color::PAPER);
    writer.text(text, Font::SMALL, (WARNING_START, middle), Color::BLACK);
    if is_dismissible {
        let area = Area::sized(
            end + WARNING_GAP,
            middle - WARNING_BUTTON_HEIGHT / 2.0,
            button_width,
            WARNING_BUTTON_HEIGHT,
        );
        let plate = if hovered == Some(Button::Dismiss) {
            Color::YELLOW_HOVERED
        } else {
            Color::YELLOW
        };
        writer.plate(area, NOTE_RADIUS, plate);
        let place = (area.left + WARNING_BUTTON_PADDING, middle);
        writer.text(understood, Font::SMALL_BOLD, place, Color::BLACK);
        writer.sheet.buttons.push((Button::Dismiss, area));
    }
    writer.sheet
}

pub fn dimensions(extent: Extent) -> String {
    let Extent { width, height } = extent;
    format!("{width} × {height}")
}

pub fn badge(ruler: &Ruler<'_>, extent: Extent, has_list: bool) -> Sheet {
    let text = dimensions(extent);
    let middle = BADGE_HEIGHT / 2.0;
    let mut writer = Writer::new(ruler, None);
    let end = BADGE_PADDING + ruler(&text, Font::USUAL);
    let arrow = end + BADGE_GAP + SMALL_ICON / 2.0;
    let width = if has_list {
        end + BADGE_GAP + SMALL_ICON + BADGE_PADDING
    } else {
        end + BADGE_PADDING
    };
    note(&mut writer, width, BADGE_HEIGHT, Color::YELLOW);
    writer.text(&text, Font::USUAL, (BADGE_PADDING, middle), Color::BLACK);
    if has_list {
        let center = Point::new(arrow, middle);
        writer.icon(Icon::Down, center, SMALL_ICON, Color::BLACK);
        let whole = Area::sized(0.0, 0.0, width, BADGE_HEIGHT);
        let button = Button::Open(List::Ratio);
        writer.sheet.buttons.push((button, whole));
    }
    writer.sheet
}

pub fn hint(ruler: &Ruler<'_>, button: Button, is_paused: bool) -> Option<Sheet> {
    let texts = Texts::current();
    let text = match button {
        Button::Close => format!("{}  Esc", texts.close),
        Button::Open(List::Quality) => texts.video.quality.to_owned(),
        Button::Open(List::More) => texts.recording.countdown_and_cursor.to_owned(),
        Button::Pause if is_paused => texts.video.resume.to_owned(),
        Button::Pause => texts.video.pause.to_owned(),
        Button::Ask => texts.recording.delete.to_owned(),
        _ => return None,
    };
    let mut writer = Writer::new(ruler, None);
    let width = ruler(&text, Font::SMALL_BOLD) + 2.0 * HINT_PADDING;
    note(&mut writer, width, HINT_HEIGHT, Color::PAPER);
    let place = (HINT_PADDING, HINT_HEIGHT / 2.0);
    writer.text(&text, Font::SMALL_BOLD, place, Color::BLACK);
    Some(writer.sheet)
}

fn note(writer: &mut Writer<'_>, width: f32, height: f32, color: Color) {
    writer.plate(Area::sized(0.0, 0.0, width, height), NOTE_RADIUS, color);
    writer.sheet.width = width;
    writer.sheet.height = height;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::panel::tests::ruler;

    fn progress(state: State, seconds: i64, bytes: u64) -> Progress {
        Progress {
            state,
            time: MediaTime(seconds * SECOND),
            bytes,
        }
    }

    #[test]
    fn clock_counts_minutes_beyond_an_hour() {
        for (tenths, expected) in [
            (0, "00:00"),
            (599, "00:59"),
            (610, "01:01"),
            (39_050, "65:05"),
            (72_000, "120:00"),
        ] {
            assert_eq!(clock(MediaTime(tenths * SECOND / 10)), expected);
        }
    }

    #[test]
    fn strip_keeps_its_width_while_the_numbers_grow() {
        let width = |seconds, bytes| {
            recording(&ruler, None, &progress(State::Recording, seconds, bytes)).width
        };
        assert_eq!(width(0, 0), width(3_599, 94_000_000));
        assert!(width(60_000, 12_000_000_000) > width(0, 0));
    }

    #[test]
    fn recording_waits_for_a_target() {
        let has_record = |is_ready| {
            let sheet = choosing(&ruler, None, Aim::Window, "1080p, 30", is_ready);
            sheet
                .buttons
                .iter()
                .any(|(button, _)| *button == Button::Record)
        };
        assert!(has_record(true));
        assert!(!has_record(false));
    }

    #[test]
    fn answers_fit_into_the_question() {
        let sheet = question(&ruler, None);
        assert_eq!(sheet.buttons.len(), 3);
        let last = sheet.buttons[2].1;
        assert!(last.right <= QUESTION_WIDTH - QUESTION_PADDING);
        assert_eq!(last.bottom, QUESTION_HEIGHT - QUESTION_PADDING);
    }

    #[test]
    fn only_a_region_offers_other_sizes() {
        let extent = Extent {
            width: 1280,
            height: 720,
        };
        assert_eq!(badge(&ruler, extent, true).buttons.len(), 1);
        assert_eq!(badge(&ruler, extent, false).buttons.len(), 0);
    }

    #[test]
    fn hint_of_the_pause_tells_what_will_happen() {
        let text = |is_paused| {
            let sheet = hint(&ruler, Button::Pause, is_paused).unwrap();
            sheet.width
        };
        assert_ne!(text(false), text(true));
        assert!(hint(&ruler, Button::Stop, false).is_none());
    }
}

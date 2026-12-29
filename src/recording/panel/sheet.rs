use std::mem;

use super::Button;
use crate::canvas::Ink;
use crate::color::Color;
use crate::geometry::{Area, Point};
use crate::icons::Icon;
use crate::perforation;

pub const STRIP_HEIGHT: f32 = 62.0;
pub const LIST_WIDTH: f32 = 310.0;
pub const CELL_GAP: f32 = 4.0;
pub const STRIP_PADDING: f32 = 14.0;
pub const LARGE_ICON: f32 = 20.0;
pub const SMALL_ICON: f32 = 13.0;
pub const SQUARE_RADIUS: f32 = 2.0;
pub const LINE: f32 = 1.0;
const DISABLED: f32 = 0.45;
const CELL_HEIGHT: f32 = 34.0;
const CELL_WIDTH: f32 = 38.0;
const CELL_PADDING: f32 = 9.0;
const YELLOW_PADDING: f32 = 15.0;
const CELL_RADIUS: f32 = 5.0;
const PART_GAP: f32 = 8.0;
const PLATE_RADIUS: f32 = 8.0;
const HOLE_INSET: f32 = 4.0;
const LIST_EDGE: f32 = 9.0;
const LIST_INNER: f32 = LIST_WIDTH - 2.0 * LIST_EDGE;
const CAPTION_HEIGHT: f32 = 26.0;
const CHIPS_EDGE: f32 = 6.0;
const CHIPS_LIFT: f32 = 3.0;
const CHIP_HEIGHT: f32 = 27.0;
const ROW_HEIGHT: f32 = 32.0;
const ROW_PADDING: f32 = 9.0;
const ROW_RADIUS: f32 = 6.0;
const MARK_SIDE: f32 = 16.0;
const CHOSEN_RING: f32 = 5.0;
const FREE_RING: f32 = 2.0;
const RULE_ROOM: f32 = 13.0;
const RULE_INSET: f32 = 2.0;
const SWITCH: (f32, f32) = (46.0, 26.0);
const SWITCH_KNOB: (f32, f32) = (19.0, 18.0);
const SWITCH_KNOB_RADIUS: f32 = 4.0;
const SWITCH_PADDING: f32 = 4.0;
const SLIDER_WIDTH: f32 = 150.0;
const SLIDER_KNOB_RADIUS: f32 = 8.0;
const TRACK_HEIGHT: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub size: f32,
    pub is_bold: bool,
}

impl Font {
    pub const USUAL: Self = Self::new(14.0, false);
    pub const BOLD: Self = Self::new(14.0, true);
    pub const SMALL: Self = Self::new(13.0, false);
    pub const SMALL_BOLD: Self = Self::new(13.0, true);
    pub const DETAIL: Self = Self::new(11.67, false);

    const fn new(size: f32, is_bold: bool) -> Self {
        Self { size, is_bold }
    }
}

pub type Ruler<'a> = dyn Fn(&str, Font) -> f32 + 'a;

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Plate {
        area: Area,
        radius: f32,
        ink: Ink,
    },
    Outline {
        area: Area,
        radius: f32,
        ink: Ink,
    },
    Dot {
        area: Area,
        ink: Ink,
    },
    Ring {
        area: Area,
        width: f32,
        ink: Ink,
    },
    Icon {
        icon: Icon,
        center: Point,
        side: f32,
        ink: Ink,
    },
    Text {
        text: String,
        font: Font,
        left: f32,
        middle: f32,
        ink: Ink,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub width: f32,
    pub height: f32,
    pub marks: Vec<Mark>,
    pub buttons: Vec<(Button, Area)>,
}

pub enum Part<'a> {
    Icon(Icon, f32),
    Text(&'a str),
    Dot(f32),
    Square(f32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Usual,
    Yellow,
    Disabled,
}

pub struct Chip<'a> {
    pub button: Button,
    pub text: &'a str,
    pub is_chosen: bool,
    pub is_possible: bool,
}

pub struct Writer<'a> {
    pub ruler: &'a Ruler<'a>,
    pub hovered: Option<Button>,
    pub sheet: Sheet,
    pub top: f32,
}

impl<'a> Writer<'a> {
    pub fn new(ruler: &'a Ruler<'a>, hovered: Option<Button>) -> Self {
        Self {
            ruler,
            hovered,
            sheet: Sheet::default(),
            top: 0.0,
        }
    }

    pub fn list(ruler: &'a Ruler<'a>, hovered: Option<Button>) -> Self {
        Self {
            top: LIST_EDGE,
            ..Self::new(ruler, hovered)
        }
    }

    pub fn plate(&mut self, area: Area, radius: f32, ink: impl Into<Ink>) {
        let ink = ink.into();
        self.sheet.marks.push(Mark::Plate { area, radius, ink });
    }

    fn outline(&mut self, area: &Area, radius: f32) {
        self.sheet.marks.push(Mark::Outline {
            area: area.grown(-LINE / 2.0),
            radius: radius - LINE / 2.0,
            ink: Color::TRACK.into(),
        });
    }

    pub fn icon(&mut self, icon: Icon, center: Point, side: f32, ink: impl Into<Ink>) {
        self.sheet.marks.push(Mark::Icon {
            icon,
            center,
            side,
            ink: ink.into(),
        });
    }

    pub fn text(
        &mut self,
        text: &str,
        font: Font,
        (left, middle): (f32, f32),
        ink: impl Into<Ink>,
    ) -> f32 {
        self.sheet.marks.push(Mark::Text {
            text: text.to_owned(),
            font,
            left,
            middle,
            ink: ink.into(),
        });
        left + (self.ruler)(text, font)
    }

    pub fn cell(
        &mut self,
        button: Button,
        parts: &[Part<'_>],
        look: Look,
        (left, top): (f32, f32),
    ) -> f32 {
        let is_usual = look == Look::Usual;
        let padding = if is_usual {
            CELL_PADDING
        } else {
            YELLOW_PADDING
        };
        let gaps = parts.len().saturating_sub(1) as f32 * PART_GAP;
        let length: f32 = parts.iter().map(|part| self.length(part)).sum::<f32>() + gaps;
        let width = (length + 2.0 * padding).max(CELL_WIDTH);
        let area = Area::sized(left, top, width, CELL_HEIGHT);
        let is_hovered = self.hovered == Some(button);
        let (plate, color) = match (look, is_hovered) {
            (Look::Usual, false) => (Color::CELL, Color::PAPER),
            (Look::Usual, true) => (Color::CELL_HOVERED, Color::PAPER),
            (Look::Yellow, true) => (Color::YELLOW_HOVERED, Color::BLACK),
            (Look::Yellow, false) | (Look::Disabled, _) => (Color::YELLOW, Color::BLACK),
        };
        let opacity = if look == Look::Disabled {
            DISABLED
        } else {
            1.0
        };
        self.plate(
            area,
            CELL_RADIUS,
            Ink {
                color: plate,
                opacity,
            },
        );
        if look != Look::Disabled {
            self.sheet.buttons.push((button, area));
        }
        let middle = area.center().y;
        let mut place = area.center().x - length / 2.0;
        for part in parts {
            self.part(part, (place, middle), Ink { color, opacity });
            place += self.length(part) + PART_GAP;
        }
        area.right
    }

    fn length(&self, part: &Part<'_>) -> f32 {
        match part {
            Part::Text(text) => (self.ruler)(text, Font::BOLD),
            Part::Icon(_, side) | Part::Dot(side) | Part::Square(side) => *side,
        }
    }

    fn part(&mut self, part: &Part<'_>, (left, middle): (f32, f32), ink: Ink) {
        let spot = |side: f32| Area::centered(Point::new(left + side / 2.0, middle), side / 2.0);
        match part {
            Part::Icon(icon, side) => self.icon(*icon, spot(*side).center(), *side, ink),
            Part::Text(text) => {
                self.text(text, Font::BOLD, (left, middle), ink);
            }
            Part::Dot(side) => self.sheet.marks.push(Mark::Dot {
                area: spot(*side),
                ink: Ink {
                    color: Color::RED,
                    ..ink
                },
            }),
            Part::Square(side) => self.plate(spot(*side), SQUARE_RADIUS, ink),
        }
    }

    pub fn finish_strip(mut self, last: f32) -> Sheet {
        let cells = mem::take(&mut self.sheet.marks);
        let width = last + STRIP_PADDING;
        let whole = Area::sized(0.0, 0.0, width, STRIP_HEIGHT);
        self.plate(whole, PLATE_RADIUS, Color::FILM);
        let bottom = STRIP_HEIGHT - HOLE_INSET - perforation::DEPTH;
        for top in [HOLE_INSET, bottom] {
            for left in perforation::centered(HOLE_INSET, width - HOLE_INSET) {
                let hole = Area::sized(left, top, perforation::LENGTH, perforation::DEPTH);
                self.plate(hole, perforation::RADIUS, Color::HOLE);
            }
        }
        self.sheet.marks.extend(cells);
        self.sheet.width = width;
        self.sheet.height = STRIP_HEIGHT;
        self.sheet
    }

    pub fn finish_list(self) -> Sheet {
        let height = self.top + LIST_EDGE;
        self.finish_plate(LIST_WIDTH, height)
    }

    pub fn finish_plate(mut self, width: f32, height: f32) -> Sheet {
        let content = mem::take(&mut self.sheet.marks);
        let whole = Area::sized(0.0, 0.0, width, height);
        self.plate(whole, PLATE_RADIUS, Color::FILM);
        self.outline(&whole, PLATE_RADIUS);
        self.sheet.marks.extend(content);
        self.sheet.width = width;
        self.sheet.height = height;
        self.sheet
    }

    pub fn caption(&mut self, text: &str) {
        let place = (LIST_EDGE + ROW_PADDING, self.top + CAPTION_HEIGHT / 2.0);
        self.text(text, Font::SMALL, place, Color::FADED);
        self.top += CAPTION_HEIGHT;
    }

    pub fn rule(&mut self) {
        let line = Area::sized(
            LIST_EDGE + RULE_INSET,
            self.top + ((RULE_ROOM - LINE) / 2.0),
            LIST_INNER - 2.0 * RULE_INSET,
            LINE,
        );
        self.plate(line, 0.0, Color::TRACK);
        self.top += RULE_ROOM;
    }

    pub fn chips(&mut self, columns: usize, chips: &[Chip<'_>]) {
        let room = LIST_INNER - 2.0 * CHIPS_EDGE;
        let gaps = (columns - 1) as f32 * CELL_GAP;
        let width = (room - gaps) / columns as f32;
        let first = self.top + CHIPS_LIFT;
        for (index, chip) in chips.iter().enumerate() {
            let column = (index % columns) as f32;
            let row = (index / columns) as f32;
            let area = Area::sized(
                LIST_EDGE + CHIPS_EDGE + column * (width + CELL_GAP),
                first + row * (CHIP_HEIGHT + CELL_GAP),
                width,
                CHIP_HEIGHT,
            );
            self.chip(chip, area);
        }
        let rows = chips.len().div_ceil(columns) as f32;
        self.top += rows * (CHIP_HEIGHT + CELL_GAP) - CELL_GAP + 2.0 * CHIPS_LIFT;
    }

    fn chip(&mut self, chip: &Chip<'_>, area: Area) {
        let is_hovered = self.hovered == Some(chip.button);
        let (plate, color, font) = match (chip.is_chosen, is_hovered) {
            (true, _) => (Color::YELLOW, Color::BLACK, Font::SMALL_BOLD),
            (false, true) => (Color::CELL_HOVERED, Color::PAPER, Font::SMALL),
            (false, false) => (Color::CELL, Color::PAPER, Font::SMALL),
        };
        let opacity = if chip.is_possible { 1.0 } else { DISABLED };
        let ink = |color| Ink { color, opacity };
        self.plate(area, CELL_RADIUS, ink(plate));
        let center = area.center();
        let left = center.x - (self.ruler)(chip.text, font) / 2.0;
        self.text(chip.text, font, (left, center.y), ink(color));
        if chip.is_possible {
            self.sheet.buttons.push((chip.button, area));
        }
    }

    fn row(&mut self, button: Button, is_possible: bool) -> (Area, Ink) {
        let area = Area::sized(LIST_EDGE, self.top, LIST_INNER, ROW_HEIGHT);
        self.top += ROW_HEIGHT;
        if is_possible {
            self.sheet.buttons.push((button, area));
            if self.hovered == Some(button) {
                self.plate(area, ROW_RADIUS, Color::CELL_HOVERED);
            }
        }
        let opacity = if is_possible { 1.0 } else { DISABLED };
        let ink = Ink {
            color: Color::PAPER,
            opacity,
        };
        (area, ink)
    }

    pub fn choice(&mut self, button: Button, is_chosen: bool, text: &str, detail: &str) {
        let (area, ink) = self.row(button, true);
        let middle = area.center().y;
        let left = area.left + ROW_PADDING;
        let mark = Area::sized(left, middle - MARK_SIDE / 2.0, MARK_SIDE, MARK_SIDE);
        let (width, color) = if is_chosen {
            (CHOSEN_RING, Color::YELLOW)
        } else {
            (FREE_RING, Color::TRACK)
        };
        self.sheet.marks.push(Mark::Ring {
            area: mark.grown(-width / 2.0),
            width,
            ink: color.into(),
        });
        let end = self.text(text, Font::USUAL, (mark.right + ROW_PADDING, middle), ink);
        let right = area.right - ROW_PADDING;
        let detail = shortened(detail, right - end - ROW_PADDING, self.ruler);
        let start = right - (self.ruler)(&detail, Font::SMALL);
        self.text(&detail, Font::SMALL, (start, middle), Color::FADED);
    }

    pub fn plain_row(&mut self, button: Button, is_possible: bool, text: &str) {
        let (area, ink) = self.row(button, is_possible);
        let place = (area.left + ROW_PADDING, area.center().y);
        self.text(text, Font::USUAL, place, ink);
    }

    pub fn switch(&mut self, button: Button, is_on: bool, text: &str) {
        self.plain_row(button, true, text);
        let middle = self.top - ROW_HEIGHT / 2.0;
        let right = LIST_EDGE + LIST_INNER - ROW_PADDING;
        let (width, height) = SWITCH;
        let body = Area::sized(right - width, middle - height / 2.0, width, height);
        let (knob_width, knob_height) = SWITCH_KNOB;
        let (plate, knob, left) = if is_on {
            let left = body.right - SWITCH_PADDING - knob_width;
            (Color::FILM, Color::YELLOW, left)
        } else {
            (Color::TRACK, Color::WHITE, body.left + SWITCH_PADDING)
        };
        self.plate(body, ROW_RADIUS, plate);
        if is_on {
            self.outline(&body, ROW_RADIUS);
        }
        let knob_area = Area::sized(left, middle - knob_height / 2.0, knob_width, knob_height);
        self.plate(knob_area, SWITCH_KNOB_RADIUS, knob);
    }

    pub fn slider(&mut self, button: Button, share: f32, text: &str) {
        let middle = self.top + ROW_HEIGHT / 2.0;
        let left = LIST_EDGE + ROW_PADDING;
        let area = Area::sized(left, self.top, SLIDER_WIDTH, ROW_HEIGHT);
        self.sheet.buttons.push((button, area));
        let track = track_of(&area);
        let line = Area {
            top: middle - TRACK_HEIGHT / 2.0,
            bottom: middle + TRACK_HEIGHT / 2.0,
            ..area
        };
        let knob = Point::new(track.left + track.width() * share, middle);
        let filled = Area {
            right: knob.x,
            ..line
        };
        self.plate(line, TRACK_HEIGHT / 2.0, Color::TRACK);
        self.plate(filled, TRACK_HEIGHT / 2.0, Color::YELLOW);
        self.sheet.marks.push(Mark::Dot {
            area: Area::centered(knob, SLIDER_KNOB_RADIUS),
            ink: Color::YELLOW.into(),
        });
        let right = LIST_EDGE + LIST_INNER - ROW_PADDING;
        let start = right - (self.ruler)(text, Font::BOLD);
        self.text(text, Font::BOLD, (start, middle), Color::PAPER);
        self.top += ROW_HEIGHT;
    }
}

pub fn track_of(slider: &Area) -> Area {
    Area {
        left: slider.left + SLIDER_KNOB_RADIUS,
        right: slider.right - SLIDER_KNOB_RADIUS,
        ..*slider
    }
}

fn shortened(text: &str, room: f32, ruler: &Ruler<'_>) -> String {
    if (ruler)(text, Font::SMALL) <= room {
        return text.to_owned();
    }
    let symbols: Vec<char> = text.chars().collect();
    let cut = |length: usize| {
        let kept: String = symbols[..length].iter().collect();
        format!("{}…", kept.trim_end())
    };
    let lengths: Vec<usize> = (1..symbols.len()).collect();
    let fitting = lengths.partition_point(|length| (ruler)(&cut(*length), Font::SMALL) <= room);
    cut(fitting)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::panel::tests::ruler;

    #[test]
    fn long_title_is_shortened_to_its_room() {
        assert_eq!(shortened("Кошка", 35.0, &ruler), "Кошка");
        assert_eq!(shortened("Кошка", 34.0, &ruler), "Кош…");
        assert_eq!(shortened("Кош ка и собака", 35.0, &ruler), "Кош…");
        assert_eq!(shortened("Кошка", 3.0, &ruler), "…");
    }

    #[test]
    fn cells_are_as_wide_as_their_content_but_not_too_narrow() {
        let mut writer = Writer::new(&ruler, None);
        let place = (14.0, 14.0);
        let icon = Part::Icon(Icon::Gear, LARGE_ICON);
        assert_eq!(
            writer.cell(Button::Close, &[icon], Look::Usual, place),
            52.0
        );
        let parts = [Part::Dot(12.0), Part::Text("Стоп")];
        let right = writer.cell(Button::Stop, &parts, Look::Yellow, place);
        assert_eq!(right, 14.0 + 15.0 + 12.0 + 8.0 + 28.0 + 15.0);
        writer.cell(Button::Record, &parts, Look::Disabled, place);
        assert_eq!(writer.sheet.buttons.len(), 2);
    }

    #[test]
    fn chips_fill_the_width_of_the_list_in_rows() {
        let chip = |is_possible| Chip {
            button: Button::Bitrate,
            text: "1",
            is_chosen: false,
            is_possible,
        };
        let mut writer = Writer::list(&ruler, None);
        writer.chips(3, &[chip(true), chip(false), chip(true), chip(true)]);
        let areas: Vec<Area> = writer.sheet.buttons.iter().map(|(_, area)| *area).collect();
        assert_eq!(areas.len(), 3);
        assert_eq!((areas[0].left, areas[0].top), (15.0, 12.0));
        assert_eq!(areas[1].right, LIST_WIDTH - 15.0);
        assert_eq!(areas[2].top, areas[0].bottom + CELL_GAP);
        assert_eq!(writer.finish_list().height, 9.0 + 3.0 + 58.0 + 3.0 + 9.0);
    }
}

use eframe::egui::{
    self, Align2, Color32, CursorIcon, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use screenshotix::geometry::{Area, Point};
use screenshotix::icons::{self, Icon};

use crate::style::{
    BLACK, CELL, CELL_HOVERED, Colors, DETAIL_SIZE, ERROR, FILM, LARGE_SIZE, OUTLINE, PAPER, RING,
    TEXT_SIZE, TITLE_SIZE, YELLOW, YELLOW_HOVERED, bold, regular,
};

const BUTTON_HEIGHT: f32 = 36.0;
const BUTTON_PADDING: f32 = 15.0;
const BUTTON_RADIUS: f32 = 8.0;
const SWITCH: Vec2 = vec2(46.0, 26.0);
const SWITCH_RADIUS: f32 = 6.0;
const KNOB: Vec2 = vec2(19.0, 18.0);
const KNOB_GAP: f32 = 4.0;
const TITLE_CENTER: f32 = 30.0;
const FIELD: Vec2 = vec2(230.0, 36.0);
const FIELD_PADDING: f32 = 12.0;
const CROSS_SIZE: f32 = 18.0;
const CROSS_ARM: f32 = 3.5;
const HINT_SIZE: f32 = 20.0;
const HINT_WIDTH: f32 = 310.0;
const DISABLED_SHARE: f32 = 0.45;
const SIGN_SIZE: f32 = 18.0;
const SIGN_GAP: f32 = 8.0;
const WORDS_LIFT: f32 = 2.0;
const SIDE_HEIGHT: f32 = 32.0;
const SIDE_PADDING: f32 = 13.0;
const SIDE_GAP: f32 = 5.0;
const SIDE_RADIUS: f32 = 7.0;
const SIDES_RADIUS: f32 = 10.0;
const CHIP_RADIUS: f32 = 5.0;
pub const SHOT: (Color32, Color32) = (YELLOW, BLACK);
pub const VIDEO: (Color32, Color32) = (ERROR, Color32::WHITE);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Usual,
    Chosen,
    Main,
}

pub enum Field {
    Empty(&'static str),
    Filled(String),
    Active(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FieldClick {
    Field,
    Cross,
}

pub fn cell(ui: &mut Ui, area: Rect, icon: Icon, title: &str, detail: Option<&str>) -> Response {
    let hovered = if detail.is_some() {
        SHOT
    } else {
        let cell = Colors::of(ui).cell;
        (cell.hovered, cell.ink)
    };
    colored_cell(ui, area, icon, title, detail, hovered)
}

pub fn video_cell(ui: &mut Ui, area: Rect, icon: Icon, title: &str, detail: &str) -> Response {
    colored_cell(ui, area, icon, title, Some(detail), VIDEO)
}

pub fn row_cell(ui: &mut Ui, area: Rect, icon: Icon, title: &str, is_enabled: bool) -> Response {
    let response = touch(ui, area, title, is_enabled);
    let cell = Colors::of(ui).cell;
    let (plate, ink) = if is_hot(&response) && is_enabled {
        VIDEO
    } else {
        (cell.plate, cell.ink)
    };
    let ink = if is_enabled { ink } else { faint(ink) };
    ui.painter().rect_filled(area, 5.0, plate);
    paint_centered_signed(ui, area.center(), icon, title, ink);
    response
}

pub fn sides(
    ui: &mut Ui,
    corner: Pos2,
    places: [(Icon, &str, (Color32, Color32)); 2],
    chosen: usize,
) -> Option<usize> {
    let widths = places.map(|(_, title, _)| signed_width(ui, title) + 2.0 * SIDE_PADDING);
    let whole = widths.iter().sum::<f32>() + 3.0 * SIDE_GAP;
    let height = SIDE_HEIGHT + 2.0 * SIDE_GAP;
    let area = Rect::from_min_size(corner - vec2(whole, 0.0), vec2(whole, height));
    let colors = Colors::of(ui);
    ui.painter().rect_filled(area, SIDES_RADIUS, colors.panel);
    paint_edge(ui, area, SIDES_RADIUS, colors.line);
    let mut clicked = None;
    let mut left = area.left() + SIDE_GAP;
    for (index, ((icon, title, look), width)) in places.into_iter().zip(widths).enumerate() {
        let start = pos2(left, area.top() + SIDE_GAP);
        let place = Rect::from_min_size(start, vec2(width, SIDE_HEIGHT));
        let response = touch(ui, place, title, true);
        let ink = if index == chosen {
            ui.painter().rect_filled(place, SIDE_RADIUS, look.0);
            look.1
        } else if is_hot(&response) {
            colors.ink
        } else {
            colors.soft
        };
        if response.has_focus() {
            paint_edge(ui, place, SIDE_RADIUS, colors.ink);
        }
        paint_centered_signed(ui, place.center(), icon, title, ink);
        if response.clicked() {
            clicked = Some(index);
        }
        left += width + SIDE_GAP;
    }
    clicked
}

pub fn chip(ui: &mut Ui, size: Vec2, title: &str, is_chosen: bool, is_enabled: bool) -> Response {
    let sense = if is_enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (area, response) = ui.allocate_exact_size(size, sense);
    let (plate, ink) = match (is_chosen, is_hot(&response) && is_enabled) {
        (true, _) => (YELLOW, BLACK),
        (false, true) => (CELL_HOVERED, PAPER),
        (false, false) => (CELL, PAPER),
    };
    let (font, ink) = match (is_chosen, is_enabled) {
        (true, _) => (bold(DETAIL_SIZE), ink),
        (false, true) => (regular(DETAIL_SIZE), ink),
        (false, false) => (regular(DETAIL_SIZE), faint(ink)),
    };
    ui.painter().rect_filled(area, CHIP_RADIUS, plate);
    if response.has_focus() {
        paint_edge(ui, area, CHIP_RADIUS, PAPER);
    }
    ui.painter()
        .text(area.center(), Align2::CENTER_CENTER, title, font, ink);
    if is_enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

fn touch(ui: &Ui, area: Rect, title: &str, is_enabled: bool) -> Response {
    let id = ui.scope_id().with(title);
    if !is_enabled {
        return ui.interact(area, id, Sense::hover());
    }
    ui.interact(area, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}

fn faint(ink: Color32) -> Color32 {
    ink.gamma_multiply(DISABLED_SHARE)
}

fn signed_width(ui: &Ui, title: &str) -> f32 {
    let words =
        ui.painter()
            .layout_no_wrap(title.to_owned(), bold(TEXT_SIZE), Color32::PLACEHOLDER);
    SIGN_SIZE + SIGN_GAP + words.size().x
}

fn paint_centered_signed(ui: &Ui, center: Pos2, icon: Icon, title: &str, ink: Color32) {
    let left = center - vec2(signed_width(ui, title) / 2.0, 0.0);
    paint_signed(ui, left, icon, SIGN_SIZE, title, ink);
}

pub fn paint_signed(ui: &Ui, left: Pos2, icon: Icon, size: f32, title: &str, ink: Color32) {
    paint_icon(ui, icon, left + vec2(size / 2.0, 0.0), size, ink);
    let start = left + vec2(size + SIGN_GAP, -WORDS_LIFT);
    ui.painter()
        .text(start, Align2::LEFT_CENTER, title, bold(TEXT_SIZE), ink);
}

fn colored_cell(
    ui: &Ui,
    area: Rect,
    icon: Icon,
    title: &str,
    detail: Option<&str>,
    hovered: (Color32, Color32),
) -> Response {
    let response = touch(ui, area, title, true);
    let is_big = detail.is_some();
    let cell = Colors::of(ui).cell;
    let (plate, ink) = if is_hot(&response) {
        hovered
    } else {
        (cell.plate, cell.ink)
    };
    let (icon_size, lift) = if is_big { (34.0, 24.0) } else { (22.0, 13.0) };
    let center = area.center();
    let write = |shift: f32, text: &str, font, color| {
        let place = center + vec2(0.0, shift);
        ui.painter()
            .text(place, Align2::CENTER_CENTER, text, font, color);
    };
    ui.painter().rect_filled(area, 5.0, plate);
    paint_icon(ui, icon, center - vec2(0.0, lift), icon_size, ink);
    write(14.0, title, bold(TEXT_SIZE), ink);
    if let Some(detail) = detail {
        write(34.0, detail, regular(DETAIL_SIZE), ink.gamma_multiply(0.75));
    }
    response
}

pub fn button(ui: &mut Ui, title: &str, look: Look) -> Response {
    let colors = Colors::of(ui);
    let words =
        ui.painter()
            .layout_no_wrap(title.to_owned(), bold(TEXT_SIZE), Color32::PLACEHOLDER);
    let size = vec2(words.size().x + 2.0 * BUTTON_PADDING, BUTTON_HEIGHT);
    let (area, response) = ui.allocate_exact_size(size, Sense::click());
    let (plate, ink) = match (look, is_hot(&response)) {
        (Look::Usual, true) => (colors.line, colors.ink),
        (Look::Usual, false) => (colors.plate, colors.ink),
        (Look::Chosen, _) => (FILM, Color32::WHITE),
        (Look::Main, true) => (YELLOW_HOVERED, BLACK),
        (Look::Main, false) => (YELLOW, BLACK),
    };
    ui.painter().rect_filled(area, BUTTON_RADIUS, plate);
    if look == Look::Chosen && ui.visuals().dark_mode {
        paint_outline(ui, area, BUTTON_RADIUS);
    }
    let start = area.center() - words.size() / 2.0;
    ui.painter().galley(start, words, ink);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn field(ui: &mut Ui, field: &Field) -> Option<FieldClick> {
    let colors = Colors::of(ui);
    let (area, response) = ui.allocate_exact_size(FIELD, Sense::click());
    let (text, plate, ink) = match field {
        Field::Empty(text) => (*text, colors.panel, colors.soft),
        Field::Filled(text) => (text.as_str(), colors.panel, colors.ink),
        Field::Active(text) => (*text, YELLOW, BLACK),
    };
    let edge = if is_hot(&response) {
        colors.soft
    } else {
        colors.line
    };
    ui.painter().rect_filled(area, BUTTON_RADIUS, plate);
    paint_edge(ui, area, BUTTON_RADIUS, edge);
    let left = area.left_center() + vec2(FIELD_PADDING, 0.0);
    ui.painter()
        .text(left, Align2::LEFT_CENTER, text, regular(TEXT_SIZE), ink);
    let is_cleared = matches!(field, Field::Filled(_)) && cross(ui, &response).clicked();
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if is_cleared {
        return Some(FieldClick::Cross);
    }
    if response.clicked() {
        response.surrender_focus();
        return Some(FieldClick::Field);
    }
    None
}

fn cross(ui: &Ui, field: &Response) -> Response {
    let center = field.rect.right_center() - vec2(FIELD_PADDING + CROSS_SIZE / 2.0, 0.0);
    let area = Rect::from_center_size(center, Vec2::splat(CROSS_SIZE));
    let response = ui.interact(area, field.id.with("cross"), Sense::click());
    let colors = Colors::of(ui);
    let plate = if is_hot(&response) {
        colors.soft
    } else {
        colors.switch
    };
    ui.painter().rect_filled(area, 5.0, plate);
    paint_cross(ui, center, CROSS_ARM, Stroke::new(2.0, colors.panel));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn switch(ui: &mut Ui, is_on: bool) -> Response {
    let (area, response) = ui.allocate_exact_size(SWITCH, Sense::click());
    let (plate, knob) = if is_on {
        (FILM, YELLOW)
    } else {
        (Colors::of(ui).switch, Color32::WHITE)
    };
    ui.painter().rect_filled(area, SWITCH_RADIUS, plate);
    if is_on && ui.visuals().dark_mode || response.has_focus() {
        paint_outline(ui, area, SWITCH_RADIUS);
    }
    let share = ui.ctx().animate_bool(response.id, is_on);
    let track = area.shrink(KNOB_GAP);
    let left = egui::lerp(track.left()..=track.right() - KNOB.x, share);
    let place = Rect::from_min_size(pos2(left, track.top()), KNOB);
    ui.painter().rect_filled(place, 3.0, knob);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn link(ui: &mut Ui, title: &str) -> Response {
    let color = Colors::of(ui).link;
    let title = ui
        .painter()
        .layout_no_wrap(title.to_owned(), bold(LARGE_SIZE), color);
    let (area, response) = ui.allocate_exact_size(title.size(), Sense::click());
    ui.painter().galley(area.min, title, color);
    if is_hot(&response) {
        let stroke = Stroke::new(1.0, color);
        ui.painter().hline(area.x_range(), area.bottom(), stroke);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn hint(ui: &mut Ui, left: Pos2, text: &str) {
    let center = left + vec2(HINT_SIZE / 2.0, 0.0);
    let area = Rect::from_center_size(center, Vec2::splat(HINT_SIZE));
    let response = ui.interact(area, ui.scope_id().with(text), Sense::hover());
    let colors = Colors::of(ui);
    let (plate, ink) = if response.hovered() {
        (colors.soft, colors.window)
    } else {
        (colors.switch, colors.ink)
    };
    let painter = ui.painter();
    painter.circle_filled(center, HINT_SIZE / 2.0, plate);
    let sign = painter.layout_no_wrap("?".to_owned(), bold(DETAIL_SIZE), ink);
    painter.galley(center - sign.mesh_bounds.center().to_vec2(), sign, ink);
    response.on_hover_ui(|ui| {
        ui.set_max_width(HINT_WIDTH);
        ui.label(text);
    });
}

pub fn paint_title(ui: &Ui, area: Rect, margin: f32, title: &str) {
    ui.painter().text(
        area.min + vec2(margin, TITLE_CENTER),
        Align2::LEFT_CENTER,
        title,
        bold(TITLE_SIZE),
        Colors::of(ui).ink,
    );
}

pub fn paint_cross(ui: &Ui, center: Pos2, arm: f32, stroke: Stroke) {
    for side in [-1.0, 1.0] {
        let arm = vec2(arm, arm * side);
        ui.painter()
            .line_segment([center - arm, center + arm], stroke);
    }
}

pub fn paint_ring(ui: &Ui, area: Rect) {
    let place = Area::around(to_point(area.min), to_point(area.max));
    paint_lines(ui, &icons::ring(&place), Stroke::new(3.0, RING));
}

pub fn is_hot(response: &Response) -> bool {
    response.hovered() || response.has_focus()
}

fn paint_icon(ui: &Ui, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let place = Area::centered(to_point(center), size / 2.0);
    paint_lines(ui, &icon.lines(&place), Stroke::new(size * 0.075, color));
}

fn paint_outline(ui: &Ui, area: Rect, radius: f32) {
    paint_edge(ui, area, radius, OUTLINE);
}

fn paint_edge(ui: &Ui, area: Rect, radius: f32, color: Color32) {
    let stroke = Stroke::new(1.0, color);
    ui.painter()
        .rect_stroke(area, radius, stroke, StrokeKind::Inside);
}

fn paint_lines(ui: &Ui, lines: &[Vec<Point>], stroke: Stroke) {
    for line in lines {
        let points: Vec<Pos2> = line.iter().map(|point| pos2(point.x, point.y)).collect();
        for end in [points.first(), points.last()].into_iter().flatten() {
            ui.painter()
                .circle_filled(*end, stroke.width / 2.0, stroke.color);
        }
        ui.painter().add(Shape::line(points, stroke));
    }
}

const fn to_point(place: Pos2) -> Point {
    Point::new(place.x, place.y)
}

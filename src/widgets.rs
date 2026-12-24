use eframe::egui::{
    self, Align2, Color32, CursorIcon, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use screenshotix::geometry::{Area, Point};
use screenshotix::icons::{self, Icon};

use crate::style::{
    BLACK, Colors, DETAIL_SIZE, OUTLINE, RING, TEXT_SIZE, TITLE_SIZE, YELLOW, YELLOW_HOVERED, bold,
    regular,
};

const BUTTON_HEIGHT: f32 = 36.0;
const BUTTON_PADDING: f32 = 15.0;
const BUTTON_RADIUS: f32 = 8.0;
const SWITCH: Vec2 = vec2(46.0, 26.0);
const SWITCH_RADIUS: f32 = 6.0;
const KNOB: Vec2 = vec2(19.0, 18.0);
const KNOB_GAP: f32 = 4.0;
const TITLE_CENTER: f32 = 30.0;
const LINK_GAP: f32 = 5.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Usual,
    Chosen,
    Main,
}

pub fn cell(ui: &mut Ui, area: Rect, icon: Icon, title: &str, detail: Option<&str>) -> Response {
    let id = ui.scope_id().with(title);
    let response = ui
        .interact(area, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let is_big = detail.is_some();
    let cell = Colors::of(ui).cell;
    let (plate, ink) = match (is_hot(&response), is_big) {
        (true, true) => (YELLOW, BLACK),
        (true, false) => (cell.hovered, cell.ink),
        _ => (cell.plate, cell.ink),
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
        (Look::Chosen, _) => (BLACK, Color32::WHITE),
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

pub fn switch(ui: &mut Ui, is_on: bool) -> Response {
    let (area, response) = ui.allocate_exact_size(SWITCH, Sense::click());
    let (plate, knob) = if is_on {
        (BLACK, YELLOW)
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

pub fn link(ui: &mut Ui, label: &str, title: &str) -> Response {
    let id = ui.scope_id().with(title);
    let [label, title] =
        [(label, regular(TEXT_SIZE)), (title, bold(TEXT_SIZE))].map(|(text, font)| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER)
        });
    let size = vec2(label.size().x + LINK_GAP + title.size().x, title.size().y);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let place = area.with_min_x(area.right() - title.size().x);
    let response = ui
        .interact(place, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let colors = Colors::of(ui);
    ui.painter().galley(area.min, label, colors.soft);
    ui.painter().galley(place.min, title, colors.link);
    if is_hot(&response) {
        let stroke = Stroke::new(1.0, colors.link);
        ui.painter().hline(place.x_range(), place.bottom(), stroke);
    }
    response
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
    let stroke = Stroke::new(1.0, OUTLINE);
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

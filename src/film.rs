use std::f32::consts::FRAC_PI_2;

use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Ui, Vec2, pos2, vec2};
use screenshotix::perforation::{DEPTH, LENGTH, RADIUS, STEP, centered, endless};

use crate::style::{Colors, Film};

const STRIP_RADIUS: f32 = 6.0;
const CORNER_STEPS: usize = 4;

pub fn paint_vertical(ui: &Ui, area: Rect) {
    let film = Colors::of(ui).film;
    let painter = ui.painter().with_clip_rect(area);
    paint_base(&painter, area, 0.0, film);
    for top in endless(area.top() + 7.0, STEP).take_while(|top| *top < area.bottom()) {
        for left in [area.left() + 6.0, area.right() - 6.0 - DEPTH] {
            paint_hole(&painter, pos2(left, top), vec2(DEPTH, LENGTH), film.hole);
        }
    }
}

pub fn paint_strip(ui: &Ui, area: Rect, film: Film) {
    paint_base(ui.painter(), area, STRIP_RADIUS, film);
    for left in centered(area.left(), area.right()) {
        for top in [area.top() + 5.0, area.bottom() - 5.0 - DEPTH] {
            paint_hole(
                ui.painter(),
                pos2(left, top),
                vec2(LENGTH, DEPTH),
                film.hole,
            );
        }
    }
}

pub fn paint_running_holes(painter: &Painter, row: Rect, shift: f32, scale: f32, color: Color32) {
    let step = STEP * scale;
    let size = vec2(LENGTH * scale, row.height());
    let painter = painter.with_clip_rect(row);
    let first = row.left() - step * shift.rem_euclid(1.0);
    for left in endless(first, step).take_while(|left| *left < row.right()) {
        paint_hole(&painter, pos2(left, row.top()), size, color);
    }
}

pub fn paint_base(painter: &Painter, area: Rect, radius: f32, film: Film) {
    let middle = film.top.lerp_to_gamma(film.bottom, 0.5);
    painter.rect_filled(area, radius, middle);
    if film.top == film.bottom {
        return;
    }
    let inner = area.shrink(if radius > 0.0 { 0.5 } else { 0.0 });
    let mut mesh = Mesh::default();
    mesh.colored_vertex(inner.center(), middle);
    for point in rounded_outline(inner, radius) {
        let share = (point.y - inner.top()) / inner.height();
        mesh.colored_vertex(point, film.top.lerp_to_gamma(film.bottom, share));
    }
    let last = mesh.vertices.len() as u32 - 1;
    for index in 1..=last {
        mesh.add_triangle(0, index, index % last + 1);
    }
    painter.add(mesh);
}

fn paint_hole(painter: &Painter, corner: Pos2, size: Vec2, color: Color32) {
    let hole = Rect::from_min_size(corner, size);
    painter.rect_filled(hole, RADIUS, color);
}

fn rounded_outline(area: Rect, radius: f32) -> Vec<Pos2> {
    let inner = area.shrink(radius);
    let corners = [
        inner.right_bottom(),
        inner.left_bottom(),
        inner.left_top(),
        inner.right_top(),
    ];
    let mut points = Vec::new();
    for (quarter, corner) in corners.into_iter().enumerate() {
        for step in 0..=CORNER_STEPS {
            let turn = quarter as f32 + step as f32 / CORNER_STEPS as f32;
            points.push(corner + radius * Vec2::angled(turn * FRAC_PI_2));
        }
    }
    points
}

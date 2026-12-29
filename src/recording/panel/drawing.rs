use std::f32::consts::TAU;

use windows_core::Result;

use super::board::Placed;
use super::sheet::{Font, LINE, Mark};
use super::veil::{Corners, Leader, Veil, shadows};
use crate::canvas::{Canvas, Graphics, Ink, Label};
use crate::color::Color;
use crate::geometry::{Area, Point, View};

const SHADE: Ink = Ink {
    color: Color(0x0008_0C14),
    opacity: 0.62,
};
const LEADER_SHADE: Ink = Ink {
    color: Color::FILM,
    opacity: 0.565,
};
const LEADER_SWEEP: Ink = Ink {
    color: Color(0x002F_4E82),
    opacity: 0.9,
};
const LEADER_LINE: Color = Color(0x00D6_E3F8);
const LEADER_SHARE: f32 = 0.36;
const INNER_CIRCLE: f32 = 0.86;
const CROSS_REACH: f32 = 1.25;
const NUMBER_SIZE: f32 = 1.15;
const NUMBER_LIFT: f32 = 0.07;
const CIRCLE_WIDTH: f32 = 3.0;
const CROSS_WIDTH: f32 = 2.0;
const SWEEP_STEPS: usize = 120;
const OUTLINE_WIDTH: f32 = 3.0;
const HANDLE_RADIUS: f32 = 6.0;
const HANDLE_BORDER: f32 = 2.0;
const ICON_LINE: f32 = 1.9 / 24.0;

pub fn ruler(graphics: &Graphics) -> impl Fn(&str, Font) -> f32 {
    |text, font| label(graphics, text, font).map_or(0.0, |label| label.width)
}

fn label(graphics: &Graphics, text: &str, font: Font) -> Result<Label> {
    if font.is_bold {
        graphics.label(text, font.size)
    } else {
        graphics.regular_label(text, font.size)
    }
}

pub fn draw(
    canvas: &Canvas<'_>,
    origin: Point,
    screen: &Area,
    veil: Option<&Veil>,
    sheets: &[Placed],
) -> Result<()> {
    if let Some(veil) = veil {
        canvas.look_from(View {
            scale: 1.0,
            offset: Point::default() - origin,
        });
        draw_veil(canvas, veil, screen)?;
    }
    for placed in sheets {
        let corner = Point::new(placed.place.left, placed.place.top);
        canvas.look_from(View {
            scale: placed.scale,
            offset: corner - origin,
        });
        for mark in &placed.sheet.marks {
            draw_mark(canvas, mark)?;
        }
    }
    Ok(())
}

fn draw_veil(canvas: &Canvas<'_>, veil: &Veil, screen: &Area) -> Result<()> {
    for shadow in shadows(screen, veil.lit.as_ref()) {
        canvas.fill(&shadow, 0.0, SHADE);
    }
    if let Some(leader) = &veil.leader {
        draw_leader(canvas, leader, veil.scale)?;
    }
    if let Some(outline) = &veil.outline {
        let width = OUTLINE_WIDTH * veil.scale;
        let line = outline.grown(-width / 2.0);
        canvas.outline(&line, 0.0, width, Color::YELLOW);
    }
    for bar in veil.corners.iter().flat_map(Corners::bars) {
        canvas.fill(&bar, 0.0, Color::YELLOW);
    }
    for place in &veil.handles {
        let dot = Area::centered(*place, HANDLE_RADIUS * veil.scale);
        canvas.fill_oval(&dot, Color::YELLOW);
        canvas.outline_oval(&dot, HANDLE_BORDER * veil.scale, Color::BLACK);
    }
    Ok(())
}

fn draw_leader(canvas: &Canvas<'_>, leader: &Leader, scale: f32) -> Result<()> {
    let area = &leader.area;
    let center = area.center();
    let radius = area.width().min(area.height()) * LEADER_SHARE;
    canvas.fill(area, 0.0, LEADER_SHADE);
    canvas.fill_figure(sweep(center, radius, leader.turn), LEADER_SWEEP)?;
    for share in [1.0, INNER_CIRCLE] {
        let circle = Area::centered(center, radius * share);
        canvas.outline_oval(&circle, CIRCLE_WIDTH * scale, LEADER_LINE);
    }
    let reach = radius * CROSS_REACH;
    let cross = [
        vec![center.offset(-reach, 0.0), center.offset(reach, 0.0)],
        vec![center.offset(0.0, -reach), center.offset(0.0, reach)],
    ];
    canvas.stroke(&cross, CROSS_WIDTH * scale, LEADER_LINE)?;
    let size = radius * NUMBER_SIZE;
    let number = canvas.graphics.label(&leader.seconds.to_string(), size)?;
    let lift = number.height / 2.0 + size * NUMBER_LIFT;
    let at = center.offset(-number.width / 2.0, -lift);
    canvas.write(&number, at, Color::YELLOW);
    Ok(())
}

fn sweep(center: Point, radius: f32, turn: f32) -> Vec<Point> {
    let steps = (turn * SWEEP_STEPS as f32).ceil().max(1.0);
    let edge = (0..=steps as usize).map(|step| {
        let angle = turn * TAU * step as f32 / steps;
        center.offset(radius * angle.sin(), -radius * angle.cos())
    });
    [center].into_iter().chain(edge).collect()
}

fn draw_mark(canvas: &Canvas<'_>, mark: &Mark) -> Result<()> {
    match mark {
        Mark::Plate { area, radius, ink } => canvas.fill(area, *radius, *ink),
        Mark::Outline { area, radius, ink } => canvas.outline(area, *radius, LINE, *ink),
        Mark::Dot { area, ink } => canvas.fill_oval(area, *ink),
        Mark::Ring { area, width, ink } => canvas.outline_oval(area, *width, *ink),
        Mark::Icon {
            icon,
            center,
            side,
            ink,
        } => {
            let lines = icon.lines(&Area::centered(*center, side / 2.0));
            canvas.stroke(&lines, side * ICON_LINE, *ink)?;
        }
        Mark::Text {
            text,
            font,
            left,
            middle,
            ink,
        } => {
            let label = label(canvas.graphics, text, *font)?;
            let at = Point::new(*left, middle - label.height / 2.0);
            canvas.write(&label, at, *ink);
        }
    }
    Ok(())
}

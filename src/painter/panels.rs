use windows_core::Result;

use super::{CARET_WIDTH, LABEL_SIZE, draw_caret, size_text, write_centered};
use crate::canvas::{Canvas, Ink, Label};
use crate::color::{Color, Tint};
use crate::editor::Editor;
use crate::geometry::{Area, Point, View};
use crate::icons::{self, Icon};
use crate::layout::{BUTTON_PADDING, Button, Field, ICON, ICON_GAP, KNOB_RADIUS, Palette, Panels};
use crate::perforation;
use crate::settings::Format;
use crate::shapes::Pen;
use crate::texts::Texts;

const SAMPLE: Color = Color(0x00EF_E9DD);
const SHADOW: Color = Color(0);
const HUE_STOPS: u8 = 6;
const PLATE_RADIUS: f32 = 8.0;
const CELL_RADIUS: f32 = 5.0;
const FIELD_RADIUS: f32 = 6.0;
const FIELD_PADDING: f32 = 8.0;
const FIELD_SIZE: f32 = 15.0;
const TITLE_SIZE: f32 = 13.0;
const TITLE_GAP: f32 = 2.0;
const HOLE_INSET: f32 = 4.0;
const DOT_RADIUS: f32 = 7.0;
const SHADES_RADIUS: f32 = 7.0;
const TRACK_HEIGHT: f32 = 4.0;
const MENU_CHECK: f32 = 18.0;
const MENU_TEXT: f32 = 38.0;
const HINT_GAP: f32 = 10.0;
const USUAL_ICON: (f32, f32) = (ICON, 1.6);
const SMALL_ICON: (f32, f32) = (15.0, 1.25);

pub fn draw(canvas: &Canvas<'_>, editor: &Editor, panels: &Panels) -> Result<()> {
    canvas.look_from(View {
        scale: panels.scale,
        ..View::default()
    });
    let painter = PanelPainter {
        canvas,
        editor,
        panels,
        texts: Texts::current(),
    };
    painter.draw_badge()?;
    painter.draw_film();
    painter.draw_buttons(&panels.strip_buttons)?;
    painter.draw_ring()?;
    if let Some(palette) = &panels.palette {
        painter.draw_palette(palette)?;
    }
    if let Some(menu) = &panels.menu {
        painter.draw_plate(menu);
    }
    painter.draw_buttons(&panels.popup_buttons)?;
    painter.draw_hint()
}

struct PanelPainter<'a> {
    canvas: &'a Canvas<'a>,
    editor: &'a Editor,
    panels: &'a Panels,
    texts: &'static Texts,
}

impl PanelPainter<'_> {
    fn draw_badge(&self) -> Result<()> {
        let badge = &self.panels.badge;
        self.canvas.fill(badge, CELL_RADIUS, Color::YELLOW);
        let size = self.label(&size_text(self.editor), LABEL_SIZE)?;
        write_centered(self.canvas, &size, badge.center(), Color::BLACK);
        Ok(())
    }

    fn draw_film(&self) {
        let Panels { film, actions, .. } = self.panels;
        let column = Area {
            bottom: actions.bottom,
            ..*film
        };
        self.canvas.fill(&column, PLATE_RADIUS, Color::BLACK);
        self.canvas.fill(actions, PLATE_RADIUS, Color::BLACK);

        let (length, depth) = (perforation::LENGTH, perforation::DEPTH);
        let right = film.right - HOLE_INSET - depth;
        for (left, bottom) in [
            (film.left + HOLE_INSET, film.bottom),
            (right, actions.bottom),
        ] {
            for top in perforation::centered(film.top, bottom) {
                self.draw_hole(&Area::sized(left, top, depth, length));
            }
        }
        let bottom = actions.bottom - HOLE_INSET - depth;
        for (top, end) in [(actions.top + HOLE_INSET, film.left), (bottom, right)] {
            for left in perforation::centered(actions.left, end) {
                self.draw_hole(&Area::sized(left, top, length, depth));
            }
        }
    }

    fn draw_hole(&self, area: &Area) {
        self.canvas.fill(area, perforation::RADIUS, Color::HOLE);
    }

    fn draw_ring(&self) -> Result<()> {
        let tool = Button::Tool(self.editor.tool);
        let Some(area) = self.panels.area_of(tool) else {
            return Ok(());
        };
        let place = Area {
            left: area.left - 5.0,
            top: area.top - 4.0,
            right: area.right + 5.0,
            bottom: area.bottom + 4.0,
        };
        self.canvas.stroke(&icons::ring(&place), 3.0, Color::RING)
    }

    fn draw_plate(&self, area: &Area) {
        self.canvas.fill(area, PLATE_RADIUS, Color::BLACK);
        self.canvas.outline(area, PLATE_RADIUS, 1.0, Color::TRACK);
    }

    fn draw_palette(&self, palette: &Palette) -> Result<()> {
        self.draw_plate(&palette.area);
        self.canvas.fill(&palette.divider, 0.0, Color::TRACK);
        for (button, title) in [
            (Button::Field(Field::Hex), "HEX"),
            (Button::Field(Field::Channel(0)), "R"),
            (Button::Field(Field::Channel(1)), "G"),
            (Button::Field(Field::Channel(2)), "B"),
            (Button::Thickness, self.texts.size),
            (Button::Field(Field::Thickness), "px"),
        ] {
            if let Some(area) = self.panels.area_of(button) {
                let label = self.label(title, TITLE_SIZE)?;
                let at = Point::new(area.left, area.top - TITLE_GAP - label.height);
                self.canvas.write(&label, at, Color::FADED);
            }
        }
        let sample = &palette.sample;
        self.canvas.fill(sample, FIELD_RADIUS, SAMPLE);
        let half = sample.width() * 0.35;
        let line = [-half, half].map(|shift| sample.center().offset(shift, 0.0));
        let Pen { color, thickness } = self.editor.pen;
        let thickness = thickness / self.panels.scale;
        self.canvas.inside(sample, || {
            self.canvas.stroke(&[line.to_vec()], thickness, color)
        })
    }

    fn draw_buttons(&self, buttons: &[(Button, Area)]) -> Result<()> {
        buttons
            .iter()
            .try_for_each(|(button, area)| self.draw_button(*button, area))
    }

    fn draw_button(&self, button: Button, area: &Area) -> Result<()> {
        let is_hovered = self.is_hovered(button);
        match button {
            Button::Tool(tool) => self.draw_cell(area, tool.icon(), is_hovered),
            Button::Undo => self.draw_cell(area, Icon::Undo, is_hovered),
            Button::Close => self.draw_cell(area, Icon::Close, is_hovered),
            Button::Print => self.draw_cell(area, Icon::Print, is_hovered),
            Button::Palette => {
                self.fill_cell(area, is_hovered);
                let dot = Area::centered(area.center(), DOT_RADIUS);
                self.canvas.fill_oval(&dot, self.editor.pen.color);
                self.canvas.outline_oval(&dot, 1.6, Color::WHITE);
                Ok(())
            }
            Button::Save => {
                let arrow = self.panels.area_of(Button::Formats);
                let whole = Area {
                    right: arrow.map_or(area.right, |arrow| arrow.right),
                    ..*area
                };
                self.fill_cell(&whole, is_hovered || self.is_hovered(Button::Formats));
                self.draw_labelled(area, Icon::Save, self.texts.save, Color::PAPER)
            }
            Button::Formats => {
                let center = area.center().offset(-2.0, 0.0);
                self.draw_icon(Icon::Down, center, SMALL_ICON, Color::PAPER)
            }
            Button::Copy => {
                let plate = if is_hovered {
                    Color::YELLOW_HOVERED
                } else {
                    Color::YELLOW
                };
                self.canvas.fill(area, CELL_RADIUS, plate);
                self.draw_labelled(area, Icon::Copy, self.texts.copy, Color::BLACK)
            }
            Button::Format(format) => self.draw_format(area, format, is_hovered),
            Button::Swatch(color) => {
                self.draw_swatch(area, color);
                Ok(())
            }
            Button::Shades => self.draw_shades(area),
            Button::Hue => self.draw_hue(area),
            Button::Thickness => {
                self.draw_slider(area);
                Ok(())
            }
            Button::Field(field) => self.draw_field(area, field),
        }
    }

    fn is_hovered(&self, button: Button) -> bool {
        self.editor.hovered == Some(button)
    }

    fn fill_cell(&self, area: &Area, is_hovered: bool) {
        let color = if is_hovered {
            Color::CELL_HOVERED
        } else {
            Color::CELL
        };
        self.canvas.fill(area, CELL_RADIUS, color);
    }

    fn draw_cell(&self, area: &Area, icon: Icon, is_hovered: bool) -> Result<()> {
        self.fill_cell(area, is_hovered);
        self.draw_icon(icon, area.center(), USUAL_ICON, Color::PAPER)
    }

    fn draw_labelled(&self, area: &Area, icon: Icon, text: &str, color: Color) -> Result<()> {
        let left = area.left + BUTTON_PADDING;
        let middle = area.center().y;
        let center = Point::new(left + ICON / 2.0, middle);
        self.draw_icon(icon, center, USUAL_ICON, color)?;
        let label = self.label(text, LABEL_SIZE)?;
        self.write_from(left + ICON + ICON_GAP, middle, &label, color);
        Ok(())
    }

    fn draw_format(&self, area: &Area, format: Format, is_hovered: bool) -> Result<()> {
        if is_hovered {
            self.canvas.fill(area, FIELD_RADIUS, Color::CELL_HOVERED);
        }
        let middle = area.center().y;
        if self.editor.format == format {
            let center = Point::new(area.left + MENU_CHECK, middle);
            self.draw_icon(Icon::Check, center, SMALL_ICON, Color::PAPER)?;
        }
        let label = self.label(format.name(), LABEL_SIZE)?;
        self.write_from(area.left + MENU_TEXT, middle, &label, Color::PAPER);
        Ok(())
    }

    fn draw_swatch(&self, area: &Area, color: Color) {
        self.canvas.fill(area, CELL_RADIUS, color);
        if color.is_dark() {
            self.canvas.outline(area, CELL_RADIUS, 1.0, Color::TRACK);
        }
        if color == self.editor.pen.color {
            self.canvas
                .outline(&area.grown(3.0), CELL_RADIUS + 2.0, 2.0, Color::PAPER);
        }
    }

    fn draw_shades(&self, area: &Area) -> Result<()> {
        let tint = self.editor.tint;
        let corner = Point::new(area.left, area.top);
        let across = (corner, corner.offset(area.width(), 0.0));
        let down = (corner, corner.offset(0.0, area.height()));
        let pure = Tint::pure(tint.hue).color();
        let shadow = |opacity| Ink {
            color: SHADOW,
            opacity,
        };
        self.canvas.fill_gradient(
            area,
            SHADES_RADIUS,
            across,
            &[Color::WHITE.into(), pure.into()],
        )?;
        self.canvas
            .fill_gradient(area, SHADES_RADIUS, down, &[shadow(0.0), shadow(1.0)])?;
        self.draw_mark(Point::new(
            area.left + area.width() * tint.saturation,
            area.bottom - area.height() * tint.brightness,
        ));
        Ok(())
    }

    fn draw_hue(&self, area: &Area) -> Result<()> {
        let colors: Vec<Ink> = (0..=HUE_STOPS)
            .map(|index| f32::from(index) / f32::from(HUE_STOPS))
            .map(|hue| Tint::pure(hue).color().into())
            .collect();
        let corner = Point::new(area.left, area.top);
        let across = (corner, corner.offset(area.width(), 0.0));
        self.canvas
            .fill_gradient(area, area.height() / 2.0, across, &colors)?;
        let left = area.left + area.width() * self.editor.tint.hue;
        self.draw_mark(Point::new(left, area.center().y));
        Ok(())
    }

    fn draw_mark(&self, center: Point) {
        let ring = Area::centered(center, DOT_RADIUS);
        self.canvas.outline_oval(&ring, 4.0, Color::BLACK);
        self.canvas.outline_oval(&ring, 2.5, Color::WHITE);
    }

    fn draw_slider(&self, area: &Area) {
        let middle = area.center().y;
        let line = Area {
            top: middle - TRACK_HEIGHT / 2.0,
            bottom: middle + TRACK_HEIGHT / 2.0,
            ..*area
        };
        let track = self.panels.track_of(Button::Thickness).unwrap_or(*area);
        let share = (self.editor.pen.thickness - Pen::THINNEST) / Pen::RANGE;
        let knob = Point::new(track.left + track.width() * share, middle);
        let filled = Area {
            right: knob.x,
            ..line
        };
        self.canvas.fill(&line, TRACK_HEIGHT / 2.0, Color::TRACK);
        self.canvas.fill(&filled, TRACK_HEIGHT / 2.0, Color::YELLOW);
        self.canvas
            .fill_oval(&Area::centered(knob, KNOB_RADIUS), Color::YELLOW);
    }

    fn draw_field(&self, area: &Area, field: Field) -> Result<()> {
        let entry = self.editor.entry.as_ref();
        let entry = entry.filter(|entry| entry.field == field);
        let border = if entry.is_some() {
            Color::YELLOW
        } else {
            Color::TRACK
        };
        self.canvas.fill(area, FIELD_RADIUS, Color::DARK);
        self.canvas.outline(area, FIELD_RADIUS, 1.0, border);
        let (left, middle) = (area.left + FIELD_PADDING, area.center().y);
        let Some(entry) = entry else {
            let label = self.label(&self.editor.field_text(field), FIELD_SIZE)?;
            self.write_from(left, middle, &label, Color::PAPER);
            return Ok(());
        };
        let label = self.label(&entry.input.text, FIELD_SIZE)?;
        if entry.is_whole_selected {
            let top = middle - label.height / 2.0;
            let place = Area::sized(left, top, label.width, label.height);
            self.canvas.fill(&place, 0.0, Color::YELLOW);
            self.write_from(left, middle, &label, Color::BLACK);
            return Ok(());
        }
        let at = self.write_from(left, middle, &label, Color::PAPER);
        let look = (CARET_WIDTH, Color::PAPER);
        draw_caret(self.canvas, &label, &entry.input, at, look)
    }

    fn draw_icon(
        &self,
        icon: Icon,
        center: Point,
        (side, width): (f32, f32),
        color: Color,
    ) -> Result<()> {
        let lines = icon.lines(&Area::centered(center, side / 2.0));
        self.canvas.stroke(&lines, width, color)
    }

    fn draw_hint(&self) -> Result<()> {
        let hovered = self.editor.hovered;
        let Some((text, area)) = hovered.and_then(|button| {
            let text = hint(button, self.texts)?;
            Some((text, self.panels.area_of(button)?))
        }) else {
            return Ok(());
        };
        let label = self.label(&text, TITLE_SIZE)?;
        let (width, height) = (label.width + 20.0, label.height + 10.0);
        let Panels {
            film,
            actions,
            visible,
            ..
        } = self.panels;
        let center = area.center();
        let (left, top) = if !film.overlaps(&area) {
            (center.x - width / 2.0, actions.top - HINT_GAP - height)
        } else if film.right + HINT_GAP + width > visible.right {
            (film.left - HINT_GAP - width, center.y - height / 2.0)
        } else {
            (film.right + HINT_GAP, center.y - height / 2.0)
        };
        let place = Area::sized(left, top, width, height).kept_inside(visible);
        self.canvas.fill(&place, CELL_RADIUS, Color::PAPER);
        write_centered(self.canvas, &label, place.center(), Color::BLACK);
        Ok(())
    }

    fn label(&self, text: &str, size: f32) -> Result<Label> {
        self.canvas.graphics.label(text, size)
    }

    fn write_from(&self, left: f32, middle: f32, label: &Label, color: Color) -> Point {
        let at = Point::new(left, middle - label.height / 2.0);
        self.canvas.write(label, at, color);
        at
    }
}

fn hint(button: Button, texts: &Texts) -> Option<String> {
    match button {
        Button::Tool(tool) => Some(texts.tools[tool as usize].to_owned()),
        Button::Palette => Some(texts.color_and_size.to_owned()),
        Button::Undo => Some(format!("{}  Ctrl+Z", texts.undo)),
        Button::Close => Some(format!("{}  Esc", texts.close)),
        Button::Print => Some(format!("{}  Ctrl+P", texts.print)),
        Button::Save => Some("Ctrl+S".to_owned()),
        Button::Formats => Some(texts.format.to_owned()),
        Button::Copy => Some("Ctrl+C".to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Tool;

    #[test]
    fn every_tool_has_its_own_hint() {
        let hints = Tool::ALL.map(|tool| hint(Button::Tool(tool), Texts::current()).unwrap());
        assert_eq!(hints.each_ref().map(String::as_str), Texts::current().tools);
    }
}

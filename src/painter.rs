mod panels;

#[cfg(test)]
mod tests;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows_core::Result;

use crate::canvas::{Canvas, Graphics, Ink, Label};
use crate::color::Color;
use crate::editor::{Editor, TypedText, Typing};
use crate::geometry::{Area, Point, View};
use crate::layout::{Panels, TextWidths};
use crate::picture::Picture;
use crate::shapes::{self, Form, Pen, Shape};
use crate::texts::Texts;

const SHADE: Ink = Ink {
    color: Color(0x000A_0806),
    opacity: 0.68,
};
const BORDER: Ink = Ink {
    color: Color::WHITE,
    opacity: 0.5,
};
const MARKER_OPACITY: f32 = 0.42;
const LABEL_SIZE: f32 = 14.0;
const CARET_WIDTH: f32 = 1.5;
const HANDLE_LENGTH: f32 = 30.0;
const HANDLE_WIDTH: f32 = 5.0;
const GRIP_RADIUS: f32 = 5.5;
const FRAME_WIDTH: f32 = 1.5;
const TEXT_PADDING: f32 = 4.0;

impl TextWidths {
    pub fn new(graphics: &Graphics) -> Result<Self> {
        let texts = Texts::current();
        Ok(Self {
            save: graphics.label(texts.save, LABEL_SIZE)?.width,
            copy: graphics.label(texts.copy, LABEL_SIZE)?.width,
            size: 0.0,
        })
    }

    pub fn measure(&mut self, graphics: &Graphics, editor: &mut Editor) -> Result<()> {
        for shape in editor.shapes.iter_mut().chain(&mut editor.kept) {
            if let Shape::Text {
                text, pen, size, ..
            } = shape
            {
                let label = graphics.label(text, pen.font_size())?;
                *size = Point::new(label.width, label.height);
            }
        }
        self.size = graphics.label(&size_text(editor), LABEL_SIZE)?.width;
        Ok(())
    }
}

pub struct Images {
    picture: ID2D1Bitmap,
    blurred: Option<(ID2D1Bitmap, Area)>,
}

impl Images {
    pub fn new(canvas: &Canvas<'_>, picture: &Picture) -> Result<Self> {
        Ok(Self {
            picture: canvas.bitmap(picture)?,
            blurred: None,
        })
    }

    fn prepare<'a>(
        &mut self,
        canvas: &Canvas<'_>,
        picture: &Picture,
        mut shapes: impl Iterator<Item = &'a Shape>,
    ) -> Result<()> {
        if self.blurred.is_none() && shapes.any(Shape::is_blur) {
            let blurred = canvas.bitmap(&picture.blurred())?;
            self.blurred = Some((blurred, picture.blurred_area()));
        }
        Ok(())
    }
}

pub fn render(graphics: &Graphics, editor: &Editor, area: &Area) -> Result<Picture> {
    if editor.shapes.is_empty() {
        return Ok(editor.picture.cropped(area));
    }
    let (width, height) = (area.width() as u32, area.height() as u32);
    graphics.draw_picture(width, height, |canvas| {
        let mut images = Images::new(canvas, &editor.picture)?;
        images.prepare(canvas, &editor.picture, editor.shapes.iter())?;
        canvas.look_from(View {
            offset: Point::new(-area.left, -area.top),
            ..View::default()
        });
        canvas.draw_bitmap(&images.picture, &editor.picture.area());
        for shape in &editor.shapes {
            draw_shape(canvas, &images, shape)?;
        }
        Ok(())
    })
}

pub fn draw(
    canvas: &Canvas<'_>,
    images: &mut Images,
    editor: &Editor,
    panels: Option<&Panels>,
) -> Result<()> {
    let edited = editor.typing.as_ref().and_then(|typing| typing.edited);
    let shapes = || {
        let finished = editor.shapes.iter().enumerate();
        finished
            .filter(|(index, _)| Some(*index) != edited)
            .map(|(_, shape)| shape)
            .chain(&editor.draft)
    };
    images.prepare(canvas, &editor.picture, shapes())?;
    canvas.clear(Color::TABLE);
    let picture = editor.view.to_screen(&editor.picture.area());
    canvas.draw_bitmap(&images.picture, &picture);
    canvas.fill(&picture, 0.0, SHADE);

    let Some(selection) = editor.selection_on_screen() else {
        return Ok(());
    };
    canvas.inside(&selection, || {
        canvas.draw_bitmap(&images.picture, &picture);
        canvas.look_from(editor.view);
        for shape in shapes() {
            draw_shape(canvas, images, shape)?;
        }
        if let Some(typing) = &editor.typing {
            draw_typing(canvas, typing, &editor.pen, editor.unit())?;
        }
        Ok(())
    })?;
    canvas.look_from(View::default());

    let scale = editor.screen().scale;
    draw_frame(canvas, &selection, scale);
    draw_grips(canvas, editor, scale);
    panels.map_or(Ok(()), |panels| panels::draw(canvas, editor, panels))
}

fn draw_shape(canvas: &Canvas<'_>, images: &Images, shape: &Shape) -> Result<()> {
    match shape {
        Shape::Stretched {
            form,
            from,
            to,
            pen,
        } => draw_stretched(canvas, images, *form, (*from, *to), pen),
        Shape::Freehand {
            is_marker,
            points,
            pen,
        } => {
            let ink = Ink {
                color: pen.color,
                opacity: if *is_marker { MARKER_OPACITY } else { 1.0 },
            };
            let width = pen.line_width(*is_marker);
            let line = points.iter().map(|point| on_pixels(*point, width));
            canvas.stroke(&[line.collect()], width, ink)
        }
        Shape::Text { at, text, pen, .. } => {
            let label = canvas.graphics.label(text, pen.font_size())?;
            canvas.write(&label, *at, pen.color);
            Ok(())
        }
        Shape::Number { at, value, pen } => {
            canvas.fill_oval(&shape.area(), pen.color);
            let size = pen.number_radius() * 1.15;
            let label = canvas.graphics.label(&value.to_string(), size)?;
            let ink = if pen.color.is_light() {
                Color::BLACK
            } else {
                Color::WHITE
            };
            write_centered(canvas, &label, *at, ink);
            Ok(())
        }
    }
}

fn draw_stretched(
    canvas: &Canvas<'_>,
    images: &Images,
    form: Form,
    (from, to): (Point, Point),
    pen: &Pen,
) -> Result<()> {
    let [start, end] = [from, to].map(|point| on_pixels(point, pen.thickness));
    let area = Area::around(start, end);
    match form {
        Form::Arrow => {
            let head = shapes::arrow_head(start, end, pen).to_vec();
            canvas.stroke(&[vec![start, end], head], pen.thickness, pen.color)
        }
        Form::Line => canvas.stroke(&[vec![start, end]], pen.thickness, pen.color),
        Form::Rectangle => {
            canvas.outline(&area, 2.0, pen.thickness, pen.color);
            Ok(())
        }
        Form::Oval => {
            canvas.outline_oval(&area, pen.thickness, pen.color);
            Ok(())
        }
        Form::Blur => {
            let Some((blurred, place)) = &images.blurred else {
                return Ok(());
            };
            let mut covered = Area::around(from, to).rounded();
            covered.right += 1.0;
            covered.bottom += 1.0;
            canvas.inside(&covered, || {
                canvas.draw_bitmap(blurred, place);
                Ok(())
            })
        }
    }
}

fn on_pixels(point: Point, width: f32) -> Point {
    let half = width % 2.0 / 2.0;
    point.offset(half, half)
}

fn draw_typing(canvas: &Canvas<'_>, typing: &Typing, pen: &Pen, unit: f32) -> Result<()> {
    let label = canvas.graphics.label(&typing.input.text, pen.font_size())?;
    let place = Area::sized(typing.at.x, typing.at.y, label.width, label.height);
    let frame = place.grown(TEXT_PADDING * unit);
    canvas.outline(&frame, 2.0 * unit, unit, Color::YELLOW);
    canvas.write(&label, typing.at, pen.color);
    let width = CARET_WIDTH * unit;
    draw_caret(canvas, &label, &typing.input, typing.at, (width, pen.color))
}

fn draw_frame(canvas: &Canvas<'_>, selection: &Area, scale: f32) {
    canvas.outline(&selection.grown(0.5), 0.0, 1.0, BORDER);
    let width = HANDLE_WIDTH * scale;
    let outer = selection.grown(width);
    let length = (HANDLE_LENGTH * scale).min(outer.width().min(outer.height()) / 2.0);
    for (width, height) in [(length, width), (width, length)] {
        for left in [outer.left, outer.right - width] {
            for top in [outer.top, outer.bottom - height] {
                let bar = Area::sized(left, top, width, height);
                canvas.fill(&bar, 0.0, Color::YELLOW);
            }
        }
    }
}

fn draw_grips(canvas: &Canvas<'_>, editor: &Editor, scale: f32) {
    if let Some(frame) = editor.chosen_frame() {
        let frame = editor.view.to_screen(&frame);
        canvas.outline(&frame, 0.0, FRAME_WIDTH * scale, Color::WHITE);
        canvas.outline_dashed(&frame, FRAME_WIDTH * scale, Color::BLACK);
    }
    for (_, place) in editor.grips() {
        let center = editor.view.to_screen(&Area::centered(place, 0.0));
        let dot = center.grown(GRIP_RADIUS * scale);
        canvas.fill_oval(&dot, Color::YELLOW);
        canvas.outline_oval(&dot, 2.0 * scale, Color::BLACK);
    }
}

fn draw_caret(
    canvas: &Canvas<'_>,
    label: &Label,
    input: &TypedText,
    at: Point,
    (width, color): (f32, Color),
) -> Result<()> {
    let caret = label.caret(&input.text, input.caret)?;
    canvas.stroke(&[caret.map(|end| end + at).to_vec()], width, color)
}

fn write_centered(canvas: &Canvas<'_>, label: &Label, center: Point, color: Color) {
    let at = center.offset(-label.width / 2.0, -label.height / 2.0);
    canvas.write(label, at, color);
}

fn size_text(editor: &Editor) -> String {
    editor.selection.map_or_else(String::new, |area| {
        format!("{} × {}", area.width() as u32, area.height() as u32)
    })
}

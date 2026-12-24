use std::path::PathBuf;
use std::{env, fs};

use screenshotix::canvas::Graphics;
use screenshotix::codec;
use screenshotix::color::Color;
use screenshotix::editor::{Editor, Key, Purpose};
use screenshotix::geometry::{Area, Point};
use screenshotix::layout::{Button, Panels, Screen, TextWidths, Tool};
use screenshotix::painter::{self, Images};
use screenshotix::picture::Picture;
use screenshotix::settings::Format;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
const SCREEN: Area = Area::sized(0.0, 0.0, WIDTH as f32, HEIGHT as f32);
const PURPLE: Color = Color(0x007A_4FC4);

fn backdrop() -> Picture {
    let pixels = (0..WIDTH * HEIGHT)
        .flat_map(|index| {
            let (x, y) = (index % WIDTH, index / WIDTH);
            let is_paper = (200..900).contains(&x) && (120..600).contains(&y);
            let is_line = is_paper && y % 40 < 14 && x % 11 < 6 && (240..700).contains(&x);
            match (is_line, is_paper) {
                (true, _) => [40, 34, 30, 0],
                (_, true) => [255, 255, 255, 0],
                _ => [(150 + y / 16) as u8, (120 + x / 20) as u8, 74, 0],
            }
        })
        .collect();
    Picture::new(WIDTH, HEIGHT, pixels)
}

fn stroke(editor: &mut Editor, tool: Tool, path: &[(f32, f32)]) {
    editor.take_tool(tool);
    editor.press(Point::new(path[0].0, path[0].1), None);
    for (x, y) in path {
        editor.drag_to(Point::new(*x, *y), None);
    }
    editor.release();
}

fn sample(scale: f32) -> Editor {
    let screen = Screen {
        area: SCREEN,
        scale,
    };
    let mut editor = Editor::for_screens(backdrop(), vec![screen], Purpose::Edit);
    editor.press(Point::new(220.0, 140.0), None);
    editor.drag_to(Point::new(880.0, 580.0), None);
    editor.release();
    stroke(
        &mut editor,
        Tool::Rectangle,
        &[(236.0, 190.0), (700.0, 220.0)],
    );
    stroke(&mut editor, Tool::Arrow, &[(760.0, 330.0), (710.0, 225.0)]);
    stroke(&mut editor, Tool::Number, &[(250.0, 290.0)]);
    stroke(&mut editor, Tool::Number, &[(250.0, 330.0)]);
    stroke(&mut editor, Tool::Blur, &[(420.0, 270.0), (690.0, 300.0)]);
    editor.take_tool(Tool::Marker);
    editor.take_color(Color::YELLOW);
    stroke(&mut editor, Tool::Marker, &[(280.0, 327.0), (600.0, 327.0)]);
    editor.take_tool(Tool::Oval);
    editor.take_color(Color::BLUE);
    stroke(&mut editor, Tool::Oval, &[(300.0, 390.0), (420.0, 460.0)]);
    stroke(
        &mut editor,
        Tool::Pencil,
        &[
            (480.0, 440.0),
            (520.0, 400.0),
            (560.0, 450.0),
            (600.0, 410.0),
        ],
    );
    editor.take_tool(Tool::Text);
    editor.take_color(Color::RED);
    stroke(&mut editor, Tool::Text, &[(720.0, 360.0)]);
    editor.press_key(Key::Insert("Скинемся?".to_owned()));
    editor
}

fn paint(editor: &mut Editor, name: &str) -> (Picture, Panels) {
    let graphics = Graphics::new().unwrap();
    let mut widths = TextWidths::new(&graphics).unwrap();
    widths.measure(&graphics, editor).unwrap();
    let panels = editor.panels(&widths).unwrap();
    let picture = graphics
        .draw_picture(WIDTH, HEIGHT, |canvas| {
            let mut images = Images::new(canvas, &editor.picture)?;
            painter::draw(canvas, &mut images, editor, Some(&panels))
        })
        .unwrap();
    if let Some(folder) = env::var_os("SCREENSHOTIX_LOOK").map(PathBuf::from) {
        let bytes = codec::encode(&picture, Format::Png).unwrap();
        fs::write(folder.join(name), bytes).unwrap();
    }
    (picture, panels)
}

fn color_at(picture: &Picture, point: Point) -> Color {
    let [blue, green, red, _] = picture.pixel(point.x as u32, point.y as u32);
    Color::of([red, green, blue])
}

#[test]
fn editor_shows_frame_tools_and_buttons() {
    let mut editor = sample(1.0);
    let (picture, panels) = paint(&mut editor, "editor.png");
    assert_eq!(color_at(&picture, Point::new(222.0, 137.0)), Color::YELLOW);
    assert_ne!(picture.pixel(10, 10), editor.picture.pixel(10, 10));
    assert_eq!(picture.pixel(860, 560), editor.picture.pixel(860, 560));
    for (button, expected) in [
        (Button::Tool(Tool::Move), Color::CELL),
        (Button::Copy, Color::YELLOW),
    ] {
        let area = panels.area_of(button).unwrap();
        let inside = Point::new(area.left + 6.0, area.top + 6.0);
        assert_eq!(color_at(&picture, inside), expected, "{button:?}");
    }
}

#[test]
fn editor_shows_palette_menu_and_hint() {
    let mut editor = sample(1.0);
    editor.finish_typing();
    editor.recent_colors = vec![PURPLE];
    editor.hovered = Some(Button::Tool(Tool::Blur));
    let (hint, _) = paint(&mut editor, "editor-hint.png");
    assert_eq!(color_at(&hint, Point::new(975.0, 505.0)), Color::PAPER);

    editor.is_palette_open = true;
    let (palette, panels) = paint(&mut editor, "editor-palette.png");
    let swatch = panels.area_of(Button::Swatch(PURPLE)).unwrap().center();
    assert_eq!(color_at(&palette, swatch), PURPLE);

    editor.is_palette_open = false;
    editor.is_menu_open = true;
    editor.hovered = Some(Button::Format(Format::Jpg));
    let (menu, panels) = paint(&mut editor, "editor-menu.png");
    for (format, expected) in [
        (Format::Png, Color::BLACK),
        (Format::Jpg, Color::CELL_HOVERED),
    ] {
        let row = panels.area_of(Button::Format(format)).unwrap();
        let inside = Point::new(row.left + 6.0, row.top + 6.0);
        assert_eq!(color_at(&menu, inside), expected, "{format:?}");
    }
}

#[test]
fn editor_grows_with_the_screen_scale() {
    let mut editor = sample(1.5);
    editor.hovered = Some(Button::Print);
    let (picture, panels) = paint(&mut editor, "editor-150.png");
    let print = panels.area_of(Button::Print).unwrap().scaled(1.5);
    let inside = Point::new(print.left + 8.0, print.top + 8.0);
    assert_eq!(color_at(&picture, inside), Color::CELL_HOVERED);
    assert_eq!(color_at(&picture, Point::new(222.0, 134.0)), Color::YELLOW);
}

#[test]
fn opened_file_is_shown_whole() {
    let screen = Screen {
        area: SCREEN,
        scale: 1.0,
    };
    let mut editor = Editor::for_file(backdrop(), screen);
    let (picture, _) = paint(&mut editor, "editor-file.png");
    assert_eq!(color_at(&picture, Point::new(2.0, 2.0)), Color::TABLE);
    let shown = editor.selection_on_screen().unwrap();
    assert_eq!(shown.cut_to(&SCREEN), shown);
    assert_eq!(color_at(&picture, Point::new(741.0, 375.0)), Color::WHITE);
}

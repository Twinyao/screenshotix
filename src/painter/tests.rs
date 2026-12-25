use super::*;
use crate::editor::{Key, Purpose};
use crate::layout::{Screen, Tool};

const WHITE: [u8; 4] = [255; 4];
const RED: [u8; 4] = [0x1F, 0x32, 0xE8, 255];

fn white(width: u32, height: u32) -> Picture {
    Picture::new(width, height, vec![255; (width * height * 4) as usize])
}

fn editor(picture: Picture) -> Editor {
    let screen = Screen {
        area: picture.area(),
        scale: 1.0,
    };
    let mut editor = Editor::for_screens(picture, vec![screen], Purpose::Edit);
    editor.press(Point::new(100.0, 100.0), None);
    editor.drag_to(Point::new(500.0, 400.0), None);
    editor.release();
    editor
}

fn draw_with(editor: &mut Editor, tool: Tool, from: (f32, f32), to: (f32, f32)) {
    editor.take_tool(tool);
    editor.press(Point::new(from.0, from.1), None);
    editor.drag_to(Point::new(to.0, to.1), None);
    editor.release();
}

fn result(editor: &Editor) -> Picture {
    render(
        &Graphics::new().unwrap(),
        editor,
        &editor.selection.unwrap(),
    )
    .unwrap()
}

#[test]
fn untouched_part_is_exactly_the_screen() {
    let pixels = (0..800 * 600)
        .flat_map(|index: u32| [index as u8, (index / 7) as u8, (index / 800) as u8, 0])
        .collect();
    let mut editor = editor(Picture::new(800, 600, pixels));
    let expected = editor.picture.cropped(&editor.selection.unwrap());
    assert!(result(&editor) == expected);
    editor.shapes.push(Shape::Number {
        at: Point::new(700.0, 500.0),
        value: 1,
        pen: editor.pen,
    });
    assert!(result(&editor) == expected);
}

#[test]
fn every_tool_leaves_a_mark_in_its_place() {
    for (tool, x, y) in [
        (Tool::Arrow, 150, 150),
        (Tool::Line, 150, 150),
        (Tool::Pencil, 150, 150),
        (Tool::Rectangle, 50, 150),
        (Tool::Oval, 150, 50),
        (Tool::Number, 250, 238),
    ] {
        let mut editor = editor(white(800, 600));
        draw_with(&mut editor, tool, (150.0, 150.0), (350.0, 350.0));
        let picture = result(&editor);
        assert_eq!(picture.pixel(x, y), RED, "{tool:?}");
        assert_eq!(picture.pixel(390, 10), WHITE, "{tool:?}");
    }
}

#[test]
fn thinnest_lines_are_sharp() {
    for (tool, bottom) in [
        (Tool::Rectangle, 350.0),
        (Tool::Line, 150.0),
        (Tool::Pencil, 150.0),
    ] {
        let mut editor = editor(white(800, 600));
        editor.pen.thickness = Pen::THINNEST;
        draw_with(&mut editor, tool, (150.0, 150.0), (350.0, bottom));
        let picture = result(&editor);
        let column = [49, 50, 51].map(|y| picture.pixel(100, y));
        assert_eq!(column, [WHITE, RED, WHITE], "{tool:?}");
    }
}

#[test]
fn marker_is_transparent_and_even() {
    let mut editor = editor(white(800, 600));
    editor.take_tool(Tool::Marker);
    editor.press(Point::new(150.0, 200.0), None);
    for x in [300.0, 200.0, 350.0] {
        editor.drag_to(Point::new(x, 200.0), None);
    }
    editor.release();
    let picture = result(&editor);
    assert_eq!(picture.pixel(60, 100), picture.pixel(150, 100));
    assert!((101..220).contains(&picture.pixel(60, 100)[0]));
}

#[test]
fn blur_hides_small_details_only_inside() {
    let pixels = (0..800 * 600)
        .flat_map(|index: u32| [if index % 4 < 2 { 0 } else { 255 }; 4])
        .collect();
    let mut editor = editor(Picture::new(800, 600, pixels));
    draw_with(&mut editor, Tool::Blur, (150.0, 150.0), (350.0, 350.0));
    let picture = result(&editor);
    let inside = picture.cropped(&Area::sized(60.0, 60.0, 180.0, 180.0));
    assert!(
        inside
            .pixels
            .iter()
            .all(|value| (120..=135).contains(value) || *value == 255)
    );
    assert_eq!(picture.pixel(48, 100)[0], 0);
    assert_eq!(picture.pixel(50, 100)[0], 127);
}

#[test]
fn blur_reaches_the_last_pixels_of_the_screen() {
    let pixels = (0..800 * 600)
        .flat_map(|index: u32| [if index % 4 < 2 { 0 } else { 255 }; 4])
        .collect();
    let mut editor = editor(Picture::new(800, 600, pixels));
    editor.selection = Some(editor.picture.area());
    draw_with(&mut editor, Tool::Blur, (500.0, 400.0), (799.0, 599.0));
    let picture = result(&editor);
    assert_eq!(picture.pixel(799, 500)[0], 127);
    assert_eq!(picture.pixel(700, 599)[0], 127);
}

#[test]
fn text_is_written_in_the_chosen_color() {
    let mut editor = editor(white(800, 600));
    editor.pen.thickness = 14.0;
    draw_with(&mut editor, Tool::Text, (150.0, 200.0), (150.0, 200.0));
    editor.press_key(Key::Insert("Ж".to_owned()));
    editor.finish_typing();
    let picture = result(&editor);
    assert!(picture.pixels.as_chunks::<4>().0.contains(&RED));
}

#[test]
fn text_is_taken_back_after_it_was_measured() {
    let graphics = Graphics::new().unwrap();
    let mut widths = TextWidths::new(&graphics).unwrap();
    let mut editor = editor(white(800, 600));
    draw_with(&mut editor, Tool::Text, (150.0, 200.0), (150.0, 200.0));
    editor.press_key(Key::Insert("Ж".to_owned()));
    editor.finish_typing();
    widths.measure(&graphics, &mut editor).unwrap();
    assert!(editor.shapes[0].area().width() > 5.0);
    editor.press_key(Key::Undo);
    assert!(editor.shapes.is_empty());
}

#[test]
fn shapes_stay_in_place_when_the_selection_moves() {
    let mut editor = editor(white(800, 600));
    draw_with(&mut editor, Tool::Line, (150.0, 150.0), (350.0, 150.0));
    editor.take_tool(Tool::Move);
    editor.press(Point::new(300.0, 300.0), None);
    editor.drag_to(Point::new(350.0, 330.0), None);
    editor.release();
    let picture = result(&editor);
    assert_eq!(picture.pixel(50, 20), RED);
    assert_eq!((picture.width, picture.height), (400, 300));
}
